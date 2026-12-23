//! Contrôles des fragments (MP4.CHECK.05) : suite des `mfhd`, continuité des `tfdt` par piste,
//! données des `trun` dans le `mdat` du fragment, pistes des `tfhd`, références des `sidx`. Les
//! contraintes CMAF ([`super::cmaf`], MP4.CHECK.06) et les `emsg` ([`super::emsg`],
//! MP4.CHECK.07) sont vus par le même contrôleur, fragment par fragment
//! ([`FragmentChecker::see`]).
//!
//! # Segments
//!
//! Un fragment ouvre un segment si l'appelant le dit ([`Boundary::segment_start`], segment de
//! variante) ; hors variante (`Boundary::segment` à `None`), à chaque `styp`, et, tant qu'aucun
//! `styp` n'a été vu, à chaque `moof` qui commence par un point d'accès (1er échantillon de
//! chaque `traf` synchrone) : un fMP4 sans `styp` a un segment par `moof` d'image-clé, et un
//! `moof` sans point d'accès en tête est un morceau (chunk CMAF) qui continue le segment ouvert
//! (Ruling 27). ISO/IEC 23000-19 admet plusieurs fragments par segment et plusieurs morceaux
//! par fragment (Ruling 26) : seul le 1er échantillon d'un segment CMAF doit être synchrone ; le
//! découpage est décrit (`mp4-cmaf-multiple-fragments`, information, une fois par segment).
//!
//! # Sans film (fragment seul, F10)
//!
//! `mp4-tfhd-unknown-track` et `mp4-cmaf-init-has-samples` ne s'appliquent pas ; la suite des
//! `tfdt` n'est pas contrôlée (les durées peuvent venir des `trex`, inconnus) ; une durée de
//! `sidx` n'est contrôlée que si les échantillons en ont une.
//!
//! # Décision 8
//!
//! [`FragmentChecker::declare`] (discontinuité déclarée) réamorce la suite des `tfdt` et des
//! `mfhd`, et oublie les `emsg` vus (une nouvelle période peut réutiliser un `id`) : aucun trou
//! ni conflit n'est signalé à cause de la période précédente. Sans déclaration, un trou au début
//! d'un segment est signalé, avec le segment.
//!
//! # Bornes
//!
//! - Suite des `tfdt` : une valeur par piste déclarée dans le `moov` (un `track_ID` forgé n'en
//!   ajoute pas) ; oubliée pour les pistes d'un fragment coupé par une limite de lecture.
//! - Un constat par fragment et par message (par piste pour `mp4-tfdt-gap`), un par `sidx` et
//!   par champ pour `mp4-sidx-mismatch`, un par segment pour `mp4-cmaf-multiple-fragments`.
//! - Références de `sidx` en attente de leurs fragments : au plus [`MAX_PENDING_REFS`] places
//!   de file en tout (la capacité allouée d'un `sidx` compte jusqu'à ce que sa dernière
//!   référence soit close) et [`MAX_ACTIVE_SIDX`] `sidx` ; au-delà, les `sidx` suivants ne sont
//!   pas contrôlés (`mp4-count-limit`, `sidx-references`, une fois). Chaque fragment est résumé
//!   une fois par piste citée (1er synchronisme, somme des durées, instants extrêmes), puis
//!   rapproché du seul début de file de chaque `sidx` actif (références dans l'ordre des
//!   octets) : temps de l'ordre des échantillons du fragment, du nombre de `sidx` actifs et des
//!   références closes.
//! - `emsg` distincts retenus pour les conflits : au plus [`super::emsg::MAX_EMSG_EVENTS`],
//!   empreintes seulement (voir [`super::emsg`]).
//!
//! # Hors champ
//!
//! - Durée d'une référence : écart des instants de présentation les plus précoces de la
//!   référence et de la suivante du même `sidx` (fin de ses échantillons pour la dernière),
//!   ISO/IEC 14496-12 §8.16.3. La norme ne dit pas nettement si ces instants passent par la liste
//!   d'édition : le muxeur `mp4` de `FFmpeg` borne le début par le `media_time`, son muxeur `dash`
//!   non. Les deux lectures sont admises ; constat seulement si aucune ne concorde (Ruling 27).
//!   Durée et SAP ne sont pas jugés sur un fragment coupé par une limite de lecture.
//! - Pistes au-delà de `Limits::max_tracks` (absentes du film par une limite, Ruling 13) : pas
//!   de `mp4-tfhd-unknown-track` dans ce film.
//! - `mp4-trun-outside-mdat` : seul le 1er `mdat` qui suit le `moof` est accepté (ISO admet
//!   ailleurs d'autres `mdat` ou un `base_data_offset` explicite ; l'exigence demande celui-ci).
//! - `emsg` devant un morceau qui n'ouvre pas le segment : après le 1er `moof` du segment, donc
//!   signalé (les profils à faible latence qui permettraient un `emsg` par morceau ne sont pas
//!   distingués).
//! - Chemins (`sidx[n]`, `emsg[n]`) : rangs comptés parmi les boîtes que rend le lecteur depuis
//!   le début de la ressource (celles qu'une limite écarte ne sont pas comptées).
//! - Références de `sidx` vers un autre `sidx` (hiérarchie) : sautées. Une référence qui commence
//!   au-delà du dernier fragment lu (fichier coupé) n'est pas jugée.
//! - SAP de type 3 et plus (GOP ouvert) : le synchronisme du 1er échantillon n'est pas exigé.
//! - `earliest_presentation_time` du `sidx` : pas contrôlé.

use std::collections::{HashMap, HashSet, VecDeque};

use ma_core::{MsgDef, Param, Severity};

use super::{cmaf, emsg};
use crate::finding::{Finding, SubFamily};
use crate::fragment::{Fragment, Trailing};
use crate::header::FourCc;
use crate::messages::{
    MP4_COUNT_LIMIT, MP4_MFHD_NOT_INCREASING, MP4_SIDX_MISMATCH, MP4_TFDT_GAP,
    MP4_TFHD_UNKNOWN_TRACK, MP4_TRUN_OUTSIDE_MDAT,
};
use crate::movie::{Brands, Movie};
use crate::path::BoxPath;
use crate::sidx::Sidx;

/// Écart toléré entre le `tfdt` d'un fragment et la fin du précédent de la même piste : un tick
/// du timescale de la piste.
pub const TFDT_TOLERANCE_TICKS: u64 = 1;

/// Références de `sidx` en attente au plus (environ 80 octets chacune).
pub const MAX_PENDING_REFS: usize = 1 << 17;

/// `sidx` dont des références attendent encore leurs fragments, au plus.
pub const MAX_ACTIVE_SIDX: usize = 256;

/// Place d'un fragment dans la ressource lue.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Boundary {
    /// Segment de variante (numéro de la table des segments), si c'en est une : contexte
    /// `segment` des constats.
    pub segment: Option<u32>,
    /// Le fragment ouvre un segment de variante.
    pub segment_start: bool,
}

/// Segment en cours.
#[derive(Debug, Clone, Copy)]
pub(super) struct Segment {
    /// Fragments déjà vus du segment.
    pub(super) fragments: u32,
    /// `styp` du segment à marque CMAF.
    pub(super) cmaf: bool,
    /// Numéro du segment de variante.
    id: Option<u32>,
}

/// Contrôleur des fragments d'une ressource (voir le module), nourri fragment par fragment.
#[derive(Debug, Clone)]
pub struct FragmentChecker {
    /// Marques de l'init (ou du `styp` d'un fragment seul) : CMAF.
    pub(super) cmaf: bool,
    /// Pistes déclarées : `track_ID` ⇒ timescale et début du média présenté (vide sans film).
    tracks: HashMap<u32, TrackTime>,
    /// Pistes du film : `(track_ID, nœud du trak, chemin)` (segment d'initialisation).
    pub(super) init: Vec<(u32, u32, BoxPath)>,
    movie: MovieState,
    prev_sequence: Option<u32>,
    /// Fin du dernier fragment de chaque piste déclarée.
    next_dts: HashMap<u32, u64>,
    seg: Option<Segment>,
    seen_styp: bool,
    /// Dernier fragment vu et sa place (constats d'après le dernier fragment).
    last: Option<u32>,
    last_at: Boundary,
    pub(super) emsg_rank: u32,
    sidx_rank: u32,
    sidx: Queues,
    /// Fin du dernier fragment lu (références au-delà : non jugées).
    data_end: u64,
    pub(super) events: emsg::Events,
}

/// Constats d'un appel : frontière et fragment en cause.
pub(super) struct Out {
    at: Boundary,
    fragment: Option<u32>,
    pub(super) found: Vec<Finding>,
}

impl Out {
    fn new(at: Boundary, fragment: Option<u32>) -> Out {
        Out {
            at,
            fragment,
            found: Vec::new(),
        }
    }

    /// Constat `def` au fragment courant (paramètre `fragment` d'abord s'il est déclaré).
    pub(super) fn push(
        &mut self,
        (def, severity, sub): (&'static MsgDef, Severity, SubFamily),
        (offset, path): (u64, BoxPath),
        track: Option<u32>,
        params: Vec<(&'static str, Param)>,
    ) {
        self.push_at(
            self.fragment,
            (def, severity, sub),
            (offset, path),
            track,
            params,
        );
    }

    /// Comme [`Out::push`], au fragment `fragment`.
    pub(super) fn push_at(
        &mut self,
        fragment: Option<u32>,
        (def, severity, sub): (&'static MsgDef, Severity, SubFamily),
        (offset, path): (u64, BoxPath),
        track: Option<u32>,
        params: Vec<(&'static str, Param)>,
    ) {
        let mut f = Finding::new(def, severity, sub, offset, path);
        if let Some(k) = fragment
            && def.params.contains(&"fragment")
        {
            f = f.param("fragment", Param::UInt(u64::from(k) + 1));
        }
        f = params.into_iter().fold(f, |f, (n, v)| f.param(n, v));
        f.fragment = fragment;
        f.segment = self.at.segment;
        f.track = track;
        self.found.push(f);
    }

    /// Un constat `id` a déjà été émis par cet appel.
    pub(super) fn has(&self, def: &MsgDef) -> bool {
        self.found.iter().any(|f| f.def.id == def.id)
    }
}

const ERR: Severity = Severity::Error;

/// Film du contrôleur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MovieState {
    /// Fragment seul.
    Absent,
    /// Pistes coupées par `Limits::max_tracks` : une piste inconnue n'est pas une faute.
    Partial,
    Complete,
}

/// Timescale d'une piste et début de son média présenté (`media_time` de la liste d'édition).
#[derive(Debug, Clone, Copy)]
struct TrackTime {
    timescale: u32,
    start: i64,
}

/// Le film a perdu des pistes à `Limits::max_tracks` (`mp4-count-limit`, `tracks`).
fn tracks_cut(m: &Movie) -> bool {
    m.findings.iter().any(|f| {
        f.def.id == MP4_COUNT_LIMIT.id
            && f.params
                .iter()
                .any(|(n, v)| *n == "kind" && *v == Param::Text("tracks".into()))
    })
}

/// Le `moof` commence par un point d'accès : 1er échantillon de chaque `traf` synchrone (un
/// `moof` sans échantillon aussi).
fn starts_with_sap(f: &Fragment) -> bool {
    f.trafs
        .iter()
        .all(|t| t.samples.first().is_none_or(|s| s.sync))
}

fn frag(def: &'static MsgDef) -> (&'static MsgDef, Severity, SubFamily) {
    (def, ERR, SubFamily::Fragments)
}

/// Chemin `moof[r]/traf[i]` suivi de `child`.
fn traf_path(moof: u32, traf: usize, child: Option<(FourCc, u32)>) -> BoxPath {
    let mut p = vec![
        (*b"moof", moof),
        (*b"traf", u32::try_from(traf).unwrap_or(u32::MAX)),
    ];
    p.extend(child);
    BoxPath(p)
}

impl FragmentChecker {
    /// Contrôleur pour le film `movie` (`None` : fragment seul, voir le module) ; `cmaf` : les
    /// marques de l'init (ou du `styp` du fragment seul) annoncent CMAF. Un `styp` à marque CMAF
    /// rend aussi CMAF son segment.
    #[must_use]
    pub fn new(movie: Option<&Movie>, cmaf: bool) -> FragmentChecker {
        let mut tracks = HashMap::new();
        let mut init = Vec::new();
        for t in movie.iter().flat_map(|m| &m.tracks) {
            if let std::collections::hash_map::Entry::Vacant(slot) = tracks.entry(t.track_id) {
                // 1re entrée non vide de la liste d'édition (comme `crate::Timeline`).
                let start = t
                    .edits
                    .iter()
                    .find(|e| e.media_time >= 0)
                    .map_or(0, |e| e.media_time);
                slot.insert(TrackTime {
                    timescale: t.timescale,
                    start,
                });
                init.push((t.track_id, t.node, t.path.clone()));
            }
        }
        FragmentChecker {
            cmaf,
            tracks,
            init,
            movie: match movie {
                None => MovieState::Absent,
                Some(m) if tracks_cut(m) => MovieState::Partial,
                Some(_) => MovieState::Complete,
            },
            prev_sequence: None,
            next_dts: HashMap::new(),
            seg: None,
            seen_styp: false,
            last: None,
            last_at: Boundary::default(),
            emsg_rank: 0,
            sidx_rank: 0,
            sidx: Queues::default(),
            data_end: 0,
            events: emsg::Events::default(),
        }
    }

    /// Film connu (pas un fragment seul).
    pub(super) fn has_movie(&self) -> bool {
        self.movie != MovieState::Absent
    }

    /// Discontinuité déclarée : suite des `tfdt` et des `mfhd` réamorcée, `emsg` vus oubliés
    /// (décision 8).
    pub fn declare(&mut self) {
        self.next_dts.clear();
        self.prev_sequence = None;
        self.events = emsg::Events::default();
    }

    /// Ouvre un segment si `styp`/`at` le disent, ou, hors variante et sans `styp` vu, si le
    /// `moof` commence par un point d'accès (`sap`) (voir le module) ; rend vrai s'il est ouvert,
    /// et le segment en cours.
    fn begin(&mut self, styp: Option<&Brands>, at: Boundary, sap: bool) -> (bool, Segment) {
        let new = match (at.segment, self.seg) {
            (_, None) => true,
            (Some(id), Some(s)) => at.segment_start || s.id != Some(id),
            (None, Some(_)) => at.segment_start || styp.is_some() || (!self.seen_styp && sap),
        };
        let styp_cmaf = styp.is_some_and(Brands::is_cmaf);
        self.seen_styp |= styp.is_some();
        let seg = match self.seg {
            Some(mut s) if !new => {
                s.cmaf |= styp_cmaf;
                s
            }
            _ => Segment {
                fragments: 0,
                cmaf: styp_cmaf,
                id: at.segment,
            },
        };
        self.seg = Some(seg);
        (new, seg)
    }

    /// Contrôles du fragment `f`, à la place `at` (voir le module).
    pub fn see(&mut self, f: &Fragment, at: Boundary) -> Vec<Finding> {
        let (new, seg) = self.begin(f.styp.as_ref(), at, starts_with_sap(f));
        let mut o = Out::new(at, Some(f.index));
        self.mfhd(f, &mut o);
        self.trafs(f, &mut o);
        let cmaf = self.cmaf || seg.cmaf;
        if cmaf {
            cmaf::fragment(f, new, seg, &mut o);
        }
        // `emsg` après le 1er `moof` du segment : entre ce `moof` et son `mdat`, ou devant un
        // fragment qui n'ouvre pas le segment.
        let after = |e: &crate::Emsg| e.offset > f.moof_offset || !new;
        emsg::check(self, &f.emsg, &after, cmaf, &mut o);
        self.sidx(f, &mut o);
        if let Some(s) = &mut self.seg {
            s.fragments = s.fragments.saturating_add(1);
        }
        self.last = Some(f.index);
        self.last_at = at;
        o.found
    }

    /// Contrôles des boîtes lues après le dernier fragment ([`Trailing`] : `emsg`), à la place
    /// `at` ; constats au dernier fragment vu.
    pub fn see_trailing(&mut self, t: &Trailing, at: Boundary) -> Vec<Finding> {
        let had_moof = self.seg.is_some_and(|s| s.fragments > 0);
        // Sans `moof` à suivre : comme un segment qui s'ouvrirait (fMP4 sans `styp`).
        let (new, seg) = self.begin(t.styp.as_ref(), at, true);
        let mut o = Out::new(at, self.last);
        let misplaced = !new && had_moof;
        emsg::check(self, &t.emsg, &|_| misplaced, self.cmaf || seg.cmaf, &mut o);
        o.found
    }

    /// Fin de la ressource : références de `sidx` restées sans fragment de fin (voir le
    /// module).
    pub fn finish(&mut self) -> Vec<Finding> {
        let mut o = Out::new(self.last_at, self.last);
        let data_end = self.data_end;
        let cx = Judge {
            tracks: &self.tracks,
            movie: self.has_movie(),
        };
        for mut q in std::mem::take(&mut self.sidx.list) {
            q.release(&cx, None, &mut o);
            while let Some(r) = q.refs.pop_front() {
                if r.first.is_some() || r.start < data_end {
                    q.close(r, false, &cx, &mut o);
                }
            }
        }
        self.sidx.pending = 0;
        o.found
    }

    /// Suite des `mfhd`.
    fn mfhd(&mut self, f: &Fragment, o: &mut Out) {
        let Some(s) = f.sequence else {
            return;
        };
        if let Some(p) = self.prev_sequence
            && s <= p
        {
            o.push(
                frag(&MP4_MFHD_NOT_INCREASING),
                (
                    f.moof_offset,
                    BoxPath(vec![(*b"moof", f.index), (*b"mfhd", 0)]),
                ),
                None,
                vec![
                    ("sequence", Param::UInt(u64::from(s))),
                    ("previous", Param::UInt(u64::from(p))),
                ],
            );
        }
        self.prev_sequence = Some(s);
    }

    /// Pistes des `tfhd`, suite des `tfdt`, données des `trun`.
    fn trafs(&mut self, f: &Fragment, o: &mut Out) {
        // Fragment coupé par une limite : fins de piste inconnues.
        let cut = !f.findings.is_empty();
        let mut gaps: HashSet<u32> = HashSet::new();
        let mut outside: Option<(usize, u32, u32)> = None;
        let mut outside_count = 0u64;
        // D'abord la piste en cause : un `traf` d'une piste absente du `moov` (complet).
        if self.movie == MovieState::Complete
            && let Some((i, t)) = f
                .trafs
                .iter()
                .enumerate()
                .find(|(_, t)| !self.tracks.contains_key(&t.track_id))
        {
            o.push(
                frag(&MP4_TFHD_UNKNOWN_TRACK),
                (f.moof_offset, traf_path(f.index, i, Some((*b"tfhd", 0)))),
                None,
                vec![("track", Param::UInt(u64::from(t.track_id)))],
            );
        }
        for (i, t) in f.trafs.iter().enumerate() {
            let id = t.track_id;
            if self.tracks.contains_key(&id) {
                self.tfdt(f, i, t, cut, &mut gaps, o);
            }
            for s in t.samples.iter().filter(|s| s.size > 0) {
                let end = s.offset.saturating_add(u64::from(s.size));
                if !f
                    .mdat
                    .as_ref()
                    .is_some_and(|m| s.offset >= m.start && end <= m.end)
                {
                    outside_count += 1;
                    outside.get_or_insert((i, id, s.chunk));
                }
            }
        }
        if let Some((i, id, chunk)) = outside {
            o.push(
                frag(&MP4_TRUN_OUTSIDE_MDAT),
                (
                    f.moof_offset,
                    traf_path(f.index, i, Some((*b"trun", chunk.saturating_sub(1)))),
                ),
                Some(id),
                vec![
                    ("track", Param::UInt(u64::from(id))),
                    ("count", Param::UInt(outside_count)),
                ],
            );
        }
    }

    /// `tfdt` du `traf` `traf` (rang `rank`) contre la fin du précédent de sa piste (déclarée).
    fn tfdt(
        &mut self,
        fragment: &Fragment,
        rank: usize,
        traf: &crate::Traf,
        cut: bool,
        gaps: &mut HashSet<u32>,
        o: &mut Out,
    ) {
        let id = traf.track_id;
        if self.has_movie()
            && let (Some(found), Some(&expected)) = (traf.tfdt, self.next_dts.get(&id))
        {
            let delta = i128::from(found) - i128::from(expected);
            if delta.unsigned_abs() > u128::from(TFDT_TOLERANCE_TICKS) && gaps.insert(id) {
                o.push(
                    frag(&MP4_TFDT_GAP),
                    (
                        fragment.moof_offset,
                        traf_path(fragment.index, rank, Some((*b"tfdt", 0))),
                    ),
                    Some(id),
                    vec![
                        ("track", Param::UInt(u64::from(id))),
                        ("expected", Param::UInt(expected)),
                        ("found", Param::UInt(found)),
                        (
                            "delta",
                            Param::Int(i64::try_from(delta).unwrap_or(if delta < 0 {
                                i64::MIN
                            } else {
                                i64::MAX
                            })),
                        ),
                    ],
                );
            }
        }
        let end = match traf.samples.last() {
            Some(s) => Some(s.dts.saturating_add(u64::from(s.duration))),
            None => traf.tfdt.or_else(|| self.next_dts.get(&id).copied()),
        };
        match end.filter(|_| !cut) {
            Some(e) => {
                self.next_dts.insert(id, e);
            }
            None => {
                self.next_dts.remove(&id);
            }
        }
    }

    /// `sidx` du fragment mis en attente, puis le fragment rapproché des références.
    fn sidx(&mut self, f: &Fragment, o: &mut Out) {
        for s in &f.sidx {
            let rank = self.sidx_rank;
            self.sidx_rank = self.sidx_rank.saturating_add(1);
            self.add_sidx(s, rank, (f.index, o.at.segment), o);
        }
        self.data_end = self.data_end.max(f.range.end);
        let cx = Judge {
            tracks: &self.tracks,
            movie: self.has_movie(),
        };
        // Un résumé par piste citée, pas un parcours des échantillons par `sidx`.
        let mut summaries: HashMap<u32, Summary> = HashMap::new();
        for q in &mut self.sidx.list {
            let sum = summaries
                .entry(q.track)
                .or_insert_with(|| Summary::of(f, q.track));
            q.feed(f, sum, &cx, o);
        }
        let q = &mut self.sidx;
        q.list.retain(|s| {
            let keep = !s.refs.is_empty();
            if !keep {
                q.pending = q.pending.saturating_sub(s.slots);
            }
            keep
        });
    }

    fn add_sidx(
        &mut self,
        s: &Sidx,
        rank: u32,
        (fragment, segment): (u32, Option<u32>),
        o: &mut Out,
    ) {
        let q = &mut self.sidx;
        let slots = s.refs.iter().filter(|r| !r.is_sidx).count();
        if q.list.len() >= MAX_ACTIVE_SIDX || q.pending + slots > MAX_PENDING_REFS {
            if !std::mem::replace(&mut q.cut, true) {
                let limit = if q.list.len() >= MAX_ACTIVE_SIDX {
                    MAX_ACTIVE_SIDX
                } else {
                    MAX_PENDING_REFS
                };
                o.push_at(
                    Some(fragment),
                    (&MP4_COUNT_LIMIT, Severity::Warning, SubFamily::Fragments),
                    (s.offset, BoxPath(vec![(*b"sidx", rank)])),
                    None,
                    vec![
                        ("kind", Param::Text("sidx-references".into())),
                        ("limit", Param::UInt(limit as u64)),
                    ],
                );
            }
            return;
        }
        if slots == 0 {
            return;
        }
        let mut pos = s.end.saturating_add(s.first_offset);
        let mut refs = VecDeque::with_capacity(slots);
        for (k, r) in s.refs.iter().enumerate() {
            let end = pos.saturating_add(u64::from(r.size));
            if !r.is_sidx {
                refs.push_back(Ref {
                    reference: u32::try_from(k + 1).unwrap_or(u32::MAX),
                    start: pos,
                    end,
                    duration: r.duration,
                    sap: r.starts_with_sap && matches!(r.sap_type, 1 | 2),
                    first: None,
                    segment: None,
                    seen: Summary::default(),
                    cut: false,
                });
            }
            pos = end;
        }
        // La capacité allouée compte jusqu'à ce que la file soit lâchée.
        let slots = slots.max(refs.capacity());
        self.sidx.pending += slots;
        self.sidx.list.push(SidxRefs {
            offset: s.offset,
            rank,
            fragment,
            segment,
            track: s.reference_id,
            timescale: s.timescale,
            refs,
            slots,
            held: None,
            reported: [false; 3],
        });
    }
}

/// `sidx` actifs, places de file comptées, coupe déjà signalée.
#[derive(Debug, Clone, Default)]
struct Queues {
    list: Vec<SidxRefs>,
    pending: usize,
    cut: bool,
}

/// Ce qu'il faut pour juger une référence : pistes du film.
struct Judge<'a> {
    tracks: &'a HashMap<u32, TrackTime>,
    movie: bool,
}

/// Ce que disent d'une piste les échantillons vus : 1er synchronisme, somme des durées, plus
/// petit instant de présentation (`dts + cts`) et plus grande fin (`+ durée`), en ticks de la
/// piste (`None` sans échantillon).
#[derive(Debug, Clone, Copy, Default)]
struct Summary {
    first_sync: Option<bool>,
    sum: u64,
    pts: Option<(i128, i128)>,
}

impl Summary {
    /// Échantillons de la piste `track` dans le fragment `f`.
    fn of(f: &Fragment, track: u32) -> Summary {
        let mut out = Summary::default();
        for s in f
            .trafs
            .iter()
            .filter(|t| t.track_id == track)
            .flat_map(|t| &t.samples)
        {
            out.first_sync.get_or_insert(s.sync);
            out.sum = out.sum.saturating_add(u64::from(s.duration));
            let p = i128::from(s.dts) + i128::from(s.cts_offset);
            let e = p + i128::from(s.duration);
            out.pts = Some(out.pts.map_or((p, e), |(a, b)| (a.min(p), b.max(e))));
        }
        out
    }

    /// `next` ajouté (vu après `self`).
    fn merge(&mut self, next: &Summary) {
        if self.first_sync.is_none() {
            self.first_sync = next.first_sync;
        }
        self.sum = self.sum.saturating_add(next.sum);
        self.pts = match (self.pts, next.pts) {
            (Some((a, b)), Some((c, d))) => Some((a.min(c), b.max(d))),
            (p, q) => p.or(q),
        };
    }
}

/// Références d'un `sidx` en attente de leurs fragments.
#[derive(Debug, Clone)]
struct SidxRefs {
    offset: u64,
    rank: u32,
    /// Fragment qui porte le `sidx`, et son segment de variante.
    fragment: u32,
    segment: Option<u32>,
    track: u32,
    timescale: u32,
    refs: VecDeque<Ref>,
    /// Places comptées dans [`Queues::pending`] (capacité de `refs`).
    slots: usize,
    /// Référence close et juste en taille dont la durée attend le début de la suivante.
    held: Option<Ref>,
    /// Constat déjà émis : `size`, `duration`, `sap`.
    reported: [bool; 3],
}

/// Référence de données d'un `sidx` : plage d'octets et ce qu'en disent les fragments vus.
#[derive(Debug, Clone)]
struct Ref {
    reference: u32,
    start: u64,
    end: u64,
    duration: u32,
    /// SAP de type 1 ou 2 annoncé au début.
    sap: bool,
    /// 1er fragment dont le `moof` est dans la plage, et son segment de variante.
    first: Option<u32>,
    segment: Option<u32>,
    /// Échantillons de la piste du `sidx` dans la plage.
    seen: Summary,
    /// Un de ses fragments est coupé par une limite de lecture : durée et SAP non jugés.
    cut: bool,
}

/// Débuts présentés d'une référence : borné par le `media_time` de la liste d'édition, et brut.
type Starts = (i128, i128);

const FIELDS: [&str; 3] = ["size", "duration", "sap"];

impl SidxRefs {
    /// Rapproche le fragment `f` (résumé `sum` pour la piste du `sidx`) du début de la file.
    fn feed(&mut self, f: &Fragment, sum: &Summary, cx: &Judge<'_>, o: &mut Out) {
        while let Some(r) = self.refs.front_mut() {
            if r.end <= f.moof_offset {
                let Some(r) = self.refs.pop_front() else {
                    break;
                };
                self.close(r, false, cx, o);
                continue;
            }
            if r.start > f.moof_offset {
                break;
            }
            if r.first.is_none() {
                r.first = Some(f.index);
                r.segment = o.at.segment;
            }
            r.cut |= !f.findings.is_empty();
            r.seen.merge(sum);
            let ord = f.range.end.cmp(&r.end);
            if ord.is_lt() {
                break;
            }
            let Some(r) = self.refs.pop_front() else {
                break;
            };
            self.close(r, ord.is_eq(), cx, o);
        }
        if self.refs.is_empty() {
            self.release(cx, None, o);
        }
    }

    /// Référence close : `matched` si un fragment finit à sa fin. Sa durée est jugée quand le
    /// début (présenté) de la suivante est connu, ou sur sa propre fin si elle est la dernière.
    fn close(&mut self, r: Ref, matched: bool, cx: &Judge<'_>, o: &mut Out) {
        let next = if matched { self.starts(&r, cx) } else { None };
        self.release(cx, next, o);
        if !matched {
            self.report(&r, 0, o);
            return;
        }
        if r.sap && !r.cut && r.seen.first_sync == Some(false) {
            self.report(&r, 2, o);
        }
        self.held = Some(r);
    }

    /// Juge la durée de la référence tenue, jusqu'à `next` (débuts présentés de la suivante),
    /// sinon jusqu'à sa propre fin.
    fn release(&mut self, cx: &Judge<'_>, next: Option<Starts>, o: &mut Out) {
        if let Some(h) = self.held.take()
            && !self.duration_ok(&h, next, cx)
        {
            self.report(&h, 1, o);
        }
    }

    /// Débuts présentés de la référence : plus petit instant, borné par le début du média
    /// présenté (liste d'édition), et brut.
    fn starts(&self, r: &Ref, cx: &Judge<'_>) -> Option<Starts> {
        let start = cx.tracks.get(&self.track).map_or(0, |t| t.start);
        r.seen.pts.map(|(a, _)| (a.max(i128::from(start)), a))
    }

    fn report(&mut self, r: &Ref, k: usize, o: &mut Out) {
        if std::mem::replace(&mut self.reported[k], true) {
            return;
        }
        o.push_at(
            Some(r.first.unwrap_or(self.fragment)),
            frag(&MP4_SIDX_MISMATCH),
            (self.offset, BoxPath(vec![(*b"sidx", self.rank)])),
            None,
            vec![
                ("field", Param::Text(FIELDS[k].into())),
                ("reference", Param::UInt(u64::from(r.reference))),
            ],
        );
        // Segment du fragment cité, pas celui du fragment en cours.
        if let Some(last) = o.found.last_mut() {
            last.segment = if r.first.is_some() {
                r.segment
            } else {
                self.segment
            };
        }
    }

    /// Durée annoncée contre la durée présentée de la référence (de son début présenté à celui
    /// de la suivante, `next`, sinon à la fin de ses échantillons), dans l'une ou l'autre
    /// lecture (début borné par la liste d'édition, ou brut : voir le module), ramenée au
    /// timescale du `sidx` (à un tick près si les timescales diffèrent). Sans échantillon de la
    /// piste, ou fragment coupé par une limite : pas jugée ; sans film, une somme nulle (durées
    /// des `trex` inconnues) non plus.
    fn duration_ok(&self, r: &Ref, next: Option<Starts>, cx: &Judge<'_>) -> bool {
        let (Some((bounded, raw)), Some((_, end))) = (self.starts(r, cx), r.seen.pts) else {
            return true;
        };
        if r.cut || (!cx.movie && r.seen.sum == 0) {
            return true;
        }
        let ts = cx.tracks.get(&self.track).map(|t| t.timescale);
        let fits = |start: i128, to: i128| {
            let got = u128::try_from(to - start).unwrap_or(0);
            let want = u128::from(r.duration);
            match ts {
                Some(ts) if ts != self.timescale && ts > 0 => {
                    let ts = u128::from(ts);
                    let scaled = (got.saturating_mul(u128::from(self.timescale)) + ts / 2) / ts;
                    scaled.abs_diff(want) <= 1
                }
                _ => got == want,
            }
        };
        fits(bounded, next.map_or(end, |n| n.0)) || fits(raw, next.map_or(end, |n| n.1))
    }
}
