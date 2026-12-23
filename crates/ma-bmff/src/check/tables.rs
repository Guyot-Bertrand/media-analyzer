//! Tables d'échantillons (MP4.CHECK.03) : comptes de `stts`, `ctts`, `stsc` contre `stsz`,
//! `stss` dans les bornes, puis un parcours des échantillons par piste : hors du fichier, hors
//! de tout `mdat`, décodage non croissant, présentation négative sans liste d'édition ; enfin
//! les recouvrements entre morceaux de toutes les pistes (tri des morceaux, un balayage).
//!
//! Un constat par piste et par message (le 1er), avec le nombre d'occurrences de la piste
//! (`count` : échantillons, entrées de `stss`, ou morceaux pour un recouvrement).
//!
//! Piste à référence de données externe (`dref` dont une entrée n'est pas auto-contenue, MOV de
//! référence) : ses échantillons sont dans un autre fichier, leur emplacement n'est pas contrôlé
//! (ni hors du fichier, ni hors `mdat`, ni recouvrement) ; constat d'information
//! `mp4-data-external`.
//!
//! Boîte du constat : la table en cause. Un échantillon qui commence hors du fichier (ou hors de
//! tout `mdat`) met en cause l'offset de son morceau (`stco`/`co64`), un échantillon qui en
//! déborde, sa taille (`stsz`/`stz2`) ; un recouvrement, l'offset du morceau qui commence dans
//! l'autre.

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use ma_core::{MsgDef, Param, Severity};

use super::{Ctx, MAX_CHUNKS, below, tracks_by_id};
use crate::cursor::read_head;
use crate::finding::SubFamily;
use crate::header::FourCc;
use crate::messages::{
    MP4_COUNT_LIMIT, MP4_DATA_EXTERNAL, MP4_DTS_NOT_INCREASING, MP4_NEGATIVE_PTS,
    MP4_SAMPLE_COUNT_MISMATCH, MP4_SAMPLE_OUT_OF_FILE, MP4_SAMPLE_OUTSIDE_MDAT, MP4_SAMPLE_OVERLAP,
    MP4_STSS_OUT_OF_RANGE,
};
use crate::movie::Track;
use crate::path::BoxPath;
use crate::sample_entry::child;
use crate::source::ReadError;
use crate::tables::{Sample, SampleTables};
use crate::timeline::Timeline;
use crate::tree::BoxState;

/// Fin du média de chaque piste parcourue (`track_ID` → plus grand `dts + cts + durée`, en
/// timescale de la piste) : contrôle de la liste d'édition.
pub(super) type MediaEnds = HashMap<u32, i128>;

/// Tables d'une piste dans l'arbre : `stbl`, son chemin et ses filles.
struct Stbl {
    node: u32,
    path: BoxPath,
}

impl Stbl {
    fn of(cx: &Ctx<'_>, t: &Track) -> Option<Stbl> {
        let tree = cx.tree;
        let node = child(tree, t.node, *b"mdia")
            .and_then(|m| child(tree, m, *b"minf"))
            .and_then(|m| child(tree, m, *b"stbl"))?;
        Some(Stbl {
            node,
            path: below(&t.path, &[*b"mdia", *b"minf", *b"stbl"]),
        })
    }

    /// 1re table présente parmi `kinds` : son type et son nœud.
    fn table(&self, cx: &Ctx<'_>, kinds: &[FourCc]) -> Option<(FourCc, u32)> {
        kinds
            .iter()
            .find_map(|&k| child(cx.tree, self.node, k).map(|n| (k, n)))
    }

    /// Position (offset, chemin) de la table `kind` de nœud `node`.
    fn at(&self, cx: &Ctx<'_>, (kind, node): (FourCc, u32)) -> (u64, BoxPath) {
        (cx.offset(node), below(&self.path, &[kind]))
    }
}

/// Octets lus au plus de `dref` (en-têtes de ses entrées).
const DREF_HEAD: u64 = 64 << 10;

/// Entrée de `dref` sans le drapeau « auto-contenue » (0x1) : données dans un autre fichier ;
/// rend la position du `dref`. `None` sans `dref` ou sans entrée externe lue.
fn external_data(cx: &Ctx<'_>, t: &Track) -> Result<Option<(u64, BoxPath)>, ReadError> {
    let tree = cx.tree;
    let Some(dref) = child(tree, t.node, *b"mdia")
        .and_then(|m| child(tree, m, *b"minf"))
        .and_then(|m| child(tree, m, *b"dinf"))
        .and_then(|d| child(tree, d, *b"dref"))
    else {
        return Ok(None);
    };
    let b = read_head(cx.src, tree, dref, DREF_HEAD)?;
    let count = b
        .get(4..8)
        .map_or(0, |c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]));
    let mut pos = 8usize;
    for _ in 0..count {
        let Some(e) = b.get(pos..pos.saturating_add(12)) else {
            break;
        };
        if e[11] & 1 == 0 {
            return Ok(Some((
                cx.offset(dref),
                below(&t.path, &[*b"mdia", *b"minf", *b"dinf", *b"dref"]),
            )));
        }
        let size = u32::from_be_bytes([e[0], e[1], e[2], e[3]]) as usize;
        if size < 12 {
            break;
        }
        pos = pos.saturating_add(size);
    }
    Ok(None)
}

/// Morceau (échantillons contigus d'un même morceau) : octets `[start, end)`, piste (rang dans
/// `tables`), rang (à partir de 0) de son 1er échantillon.
#[derive(Debug, Clone, Copy)]
struct Chunk {
    start: u64,
    end: u64,
    track: u32,
    first: u64,
}

/// Plages de charge des `mdat` du premier niveau, dans l'ordre du fichier ; `None` si l'arbre
/// ne couvre pas le fichier (film fragmenté lu jusqu'au `moov`, limite atteinte).
fn mdat_ranges(cx: &Ctx<'_>) -> Option<Vec<(u64, u64)>> {
    let tree = cx.tree;
    let len = cx.src.len();
    if tree
        .findings
        .iter()
        .any(|f| f.def.id == crate::messages::MP4_BOX_LIMIT.id)
    {
        return None;
    }
    let end = tree
        .roots
        .iter()
        .map(|&r| tree.nodes[r as usize].header.end())
        .max()?;
    if end < len {
        return None;
    }
    Some(
        tree.roots
            .iter()
            .map(|&r| &tree.nodes[r as usize])
            .filter(|n| &n.header.kind == b"mdat" && !matches!(n.state, BoxState::Invalid { .. }))
            .map(|n| (n.header.payload().start, n.header.end().min(len)))
            .collect(),
    )
}

/// `mdat` qui contient l'octet `at` (`[début, fin)`).
fn mdat_of(mdats: &[(u64, u64)], at: u64) -> Option<(u64, u64)> {
    let i = mdats.partition_point(|m| m.0 <= at);
    let m = *mdats.get(i.checked_sub(1)?)?;
    (at < m.1).then_some(m)
}

pub(super) fn check(
    cx: &mut Ctx<'_>,
    tables: &[(u32, &SampleTables)],
) -> Result<MediaEnds, ReadError> {
    let by_id = tracks_by_id(cx.movie);
    let mdats = mdat_ranges(cx);
    let mut ends = MediaEnds::new();
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut chunks_cut = false;
    // Morceau à recouvrement à signaler, par piste (rang dans `tables`) : position de son stco.
    let mut stco_at: Vec<Option<(u64, BoxPath)>> = vec![None; tables.len()];
    for (k, &(id, t)) in tables.iter().enumerate() {
        cx.cancelled()?;
        let Some(track) = by_id.get(&id).copied() else {
            continue;
        };
        let Some(stbl) = Stbl::of(cx, track) else {
            continue;
        };
        counts(cx, track, &stbl, t);
        let external = external_data(cx, track)?;
        if let Some(at) = external.clone() {
            let f = cx.push(
                &MP4_DATA_EXTERNAL,
                Severity::Info,
                SubFamily::Samples,
                at,
                vec![("track", Param::UInt(u64::from(id)))],
            );
            f.track = Some(id);
        }
        let scan = Scan {
            id,
            k: u32::try_from(k).unwrap_or(u32::MAX),
            track,
            stbl: &stbl,
            mdats: mdats.as_deref(),
            located: external.is_none(),
        };
        let end = scan.run(cx, t, &mut chunks, &mut chunks_cut)?;
        ends.insert(id, end);
        stco_at[k] = stbl
            .table(cx, &[*b"stco", *b"co64"])
            .map(|x| stbl.at(cx, x));
    }
    if chunks_cut && let Some(moov) = cx.movie.moov {
        let at = (cx.offset(moov), BoxPath(vec![(*b"moov", 0)]));
        cx.push(
            &MP4_COUNT_LIMIT,
            Severity::Warning,
            SubFamily::Samples,
            at,
            vec![
                ("kind", Param::Text("chunks".into())),
                ("limit", Param::UInt(MAX_CHUNKS as u64)),
            ],
        );
    }
    overlaps(cx, tables, chunks, &stco_at)?;
    Ok(ends)
}

/// Constat d'une piste (`track`, et `sample` à partir de 1 s'il y en a un) ; rend son rang dans
/// `cx.out` (compte d'occurrences ajouté ensuite, [`set_count`]).
fn push_track(
    cx: &mut Ctx<'_>,
    def: &'static MsgDef,
    at: (u64, BoxPath),
    id: u32,
    sample: Option<u64>,
    mut params: Vec<(&'static str, Param)>,
) -> usize {
    let mut all = vec![("track", Param::UInt(u64::from(id)))];
    if let Some(s) = sample {
        all.push(("sample", Param::UInt(s)));
    }
    all.append(&mut params);
    let f = cx.push(def, Severity::Error, SubFamily::Samples, at, all);
    f.track = Some(id);
    f.sample = sample;
    cx.out.len() - 1
}

/// Ajoute le compte d'occurrences `count` au constat de rang `at` (s'il a été émis).
fn set_count(cx: &mut Ctx<'_>, at: Option<usize>, count: u64) {
    if let Some(f) = at.and_then(|i| cx.out.get_mut(i)) {
        f.params.push(("count", Param::UInt(count)));
    }
}

/// Comptes de `stts`, `ctts` et `stsc` contre `stsz`/`stz2`, et `stss` dans les bornes. Sauté
/// (sauf `stss`) quand une limite a coupé les tables.
fn counts(cx: &mut Ctx<'_>, track: &Track, stbl: &Stbl, t: &SampleTables) {
    let id = track.track_id;
    if stbl.table(cx, &[*b"stsz", *b"stz2"]).is_none() {
        return;
    }
    let expected = t.announced;
    if t.truncated.is_none() {
        let check = |cx: &mut Ctx<'_>, kind: FourCc, count: u64| {
            if count == expected {
                return;
            }
            if let Some(x) = stbl.table(cx, &[kind]) {
                let at = stbl.at(cx, x);
                let _ = push_track(
                    cx,
                    &MP4_SAMPLE_COUNT_MISMATCH,
                    at,
                    id,
                    None,
                    vec![
                        ("table", Param::Text(crate::path::fourcc_text(kind))),
                        ("count", Param::UInt(count)),
                        ("expected", Param::UInt(expected)),
                    ],
                );
            }
        };
        check(cx, *b"stts", t.stts_count());
        check(cx, *b"ctts", t.ctts_count());
        if stbl.table(cx, &[*b"stco", *b"co64"]).is_some() {
            check(cx, *b"stsc", t.stsc_count());
        }
    }
    if let (Some(sync), Some(x)) = (t.sync_numbers(), stbl.table(cx, &[*b"stss"])) {
        let out = |s: u32| s == 0 || u64::from(s) > expected;
        if let Some(&s) = sync.iter().find(|&&s| out(s)) {
            let bad = sync.iter().filter(|&&s| out(s)).count() as u64;
            let at = stbl.at(cx, x);
            let _ = push_track(
                cx,
                &MP4_STSS_OUT_OF_RANGE,
                at,
                id,
                Some(u64::from(s)),
                vec![
                    ("samples", Param::UInt(expected)),
                    ("count", Param::UInt(bad)),
                ],
            );
        }
    }
}

/// Parcours des échantillons d'une piste.
struct Scan<'s> {
    id: u32,
    /// Rang de la piste dans `tables`.
    k: u32,
    track: &'s Track,
    stbl: &'s Stbl,
    mdats: Option<&'s [(u64, u64)]>,
    /// Échantillons dans ce fichier (pas de référence de données externe) : emplacement contrôlé.
    located: bool,
}

/// Constat d'un message pour la piste (un par message : rang dans `cx.out`) et occurrences.
#[derive(Default, Clone, Copy)]
struct Seen {
    at: Option<usize>,
    count: u64,
}

impl Seen {
    /// Compte une occurrence ; vrai pour la 1re (constat à émettre).
    fn hit(&mut self) -> bool {
        self.count += 1;
        self.count == 1
    }
}

impl Scan<'_> {
    /// Rend la fin du média (plus grand `dts + cts + durée`, 0 sans échantillon) ; ajoute les
    /// morceaux à `chunks` (au plus [`MAX_CHUNKS`], `cut` sinon).
    fn run(
        &self,
        cx: &mut Ctx<'_>,
        t: &SampleTables,
        chunks: &mut Vec<Chunk>,
        cut: &mut bool,
    ) -> Result<i128, ReadError> {
        let stts = self.stbl.table(cx, &[*b"stts"]);
        // Durées connues de `stts` (au-delà, 0 : faute de compte déjà signalée).
        let timed = if stts.is_some() && t.truncated.is_none() {
            t.stts_count()
        } else {
            0
        };
        // Présentation négative : sans entrée normale de liste d'édition (une entrée normale
        // commence la présentation à son `media_time` ≥ 0 : ce qui précède n'est pas présenté).
        let ctts = self.stbl.table(cx, &[*b"ctts"]);
        let timeline = (ctts.is_some() && !self.track.edits.iter().any(|e| e.media_time >= 0))
            .then(|| Timeline::of(self.track, cx.movie.timescale));
        let (mut dts_seen, mut negative, mut out_of_file, mut outside) = (
            Seen::default(),
            Seen::default(),
            Seen::default(),
            Seen::default(),
        );
        let mut media_end = 0i128;
        let mut prev_dts: Option<u64> = None;
        let mut open: Option<(u32, Chunk)> = None;
        for (i, s) in t.iter().enumerate() {
            if i % 4096 == 4095 && cx.cancel.load(Ordering::Relaxed) {
                return Err(ReadError::Cancelled);
            }
            let rank = i as u64;
            let n = rank + 1;
            media_end = media_end
                .max(i128::from(s.dts) + i128::from(s.cts_offset) + i128::from(s.duration));
            if let (Some(p), Some(x)) = (prev_dts, stts)
                && rank <= timed
                && s.dts <= p
                && dts_seen.hit()
            {
                let at = self.stbl.at(cx, x);
                dts_seen.at = Some(push_track(
                    cx,
                    &MP4_DTS_NOT_INCREASING,
                    at,
                    self.id,
                    Some(n),
                    vec![],
                ));
            }
            prev_dts = Some(s.dts);
            if let (Some(tl), Some(x)) = (&timeline, ctts)
                && tl.common(s.dts, s.cts_offset) < 0
                && negative.hit()
            {
                let at = self.stbl.at(cx, x);
                negative.at = Some(push_track(
                    cx,
                    &MP4_NEGATIVE_PTS,
                    at,
                    self.id,
                    Some(n),
                    vec![],
                ));
            }
            if !self.located {
                continue;
            }
            let end = s.offset.saturating_add(u64::from(s.size));
            if !self.located(cx, t, (&s, n), &mut out_of_file, &mut outside) {
                continue;
            }
            match &mut open {
                Some((chunk, c)) if *chunk == s.chunk && c.end == s.offset => c.end = end,
                _ => {
                    if let Some((_, c)) = open.take() {
                        keep(chunks, c, cut);
                    }
                    open = Some((
                        s.chunk,
                        Chunk {
                            start: s.offset,
                            end,
                            track: self.k,
                            first: rank,
                        },
                    ));
                }
            }
        }
        if let Some((_, c)) = open {
            keep(chunks, c, cut);
        }
        for seen in [dts_seen, negative, out_of_file, outside] {
            set_count(cx, seen.at, seen.count);
        }
        Ok(media_end)
    }

    /// Emplacement de l'échantillon `s` (rang `n` à partir de 1) : hors du fichier, hors de tout
    /// `mdat` (1er constat de la piste, occurrences comptées). Faux si l'échantillon n'entre pas
    /// dans un morceau (hors du fichier, ou vide).
    fn located(
        &self,
        cx: &mut Ctx<'_>,
        t: &SampleTables,
        (s, n): (&Sample, u64),
        out_of_file: &mut Seen,
        outside: &mut Seen,
    ) -> bool {
        let len = cx.src.len();
        let end = s.offset.saturating_add(u64::from(s.size));
        if end > len {
            if out_of_file.hit() {
                let x = if s.offset >= len {
                    self.stbl.table(cx, &[*b"stco", *b"co64"])
                } else {
                    self.stbl.table(cx, &[*b"stsz", *b"stz2"])
                };
                if let Some(x) = x {
                    let at = self.stbl.at(cx, x);
                    out_of_file.at = Some(push_track(
                        cx,
                        &MP4_SAMPLE_OUT_OF_FILE,
                        at,
                        self.id,
                        Some(n),
                        vec![("announced", Param::UInt(t.announced))],
                    ));
                }
            }
            return false;
        }
        if s.size == 0 {
            return false;
        }
        if let Some(mdats) = self.mdats {
            let start_in = mdat_of(mdats, s.offset);
            if start_in.is_none_or(|m| end > m.1) && outside.hit() {
                let x = if start_in.is_some() {
                    self.stbl.table(cx, &[*b"stsz", *b"stz2"])
                } else {
                    self.stbl.table(cx, &[*b"stco", *b"co64"])
                };
                if let Some(x) = x {
                    let at = self.stbl.at(cx, x);
                    outside.at = Some(push_track(
                        cx,
                        &MP4_SAMPLE_OUTSIDE_MDAT,
                        at,
                        self.id,
                        Some(n),
                        vec![],
                    ));
                }
            }
        }
        true
    }
}

fn keep(chunks: &mut Vec<Chunk>, c: Chunk, cut: &mut bool) {
    if chunks.len() < MAX_CHUNKS {
        chunks.push(c);
    } else {
        *cut = true;
    }
}

/// Recouvrements : morceaux triés par début, balayage avec la plus grande fin vue ; un constat
/// par piste (le 1er dans l'ordre du fichier), l'échantillon recouvert retrouvé par un second
/// parcours de sa piste.
fn overlaps(
    cx: &mut Ctx<'_>,
    tables: &[(u32, &SampleTables)],
    mut chunks: Vec<Chunk>,
    stco_at: &[Option<(u64, BoxPath)>],
) -> Result<(), ReadError> {
    chunks.sort_unstable_by_key(|c| (c.start, c.end, c.track, c.first));
    let mut reported = vec![false; tables.len()];
    // Morceaux de chaque piste qui commencent dans un autre (compte du constat).
    let mut overlapping = vec![0u64; tables.len()];
    // (morceau qui commence dans l'autre, morceau recouvert).
    let mut found: Vec<(Chunk, Chunk)> = Vec::new();
    let mut reach: Option<Chunk> = None;
    for c in chunks {
        if let Some(r) = reach {
            if c.start < r.end {
                overlapping[c.track as usize] += 1;
                if !reported[c.track as usize] {
                    reported[c.track as usize] = true;
                    found.push((c, r));
                }
            }
            if c.end > r.end {
                reach = Some(c);
            }
        } else {
            reach = Some(c);
        }
    }
    if found.is_empty() {
        return Ok(());
    }
    // Échantillon recouvert : celui de la piste du morceau recouvert qui contient le début de
    // l'autre ; un parcours par piste recouverte.
    let mut other = vec![None; found.len()];
    let mut by_track: HashMap<u32, Vec<usize>> = HashMap::new();
    for (q, (_, r)) in found.iter().enumerate() {
        by_track.entry(r.track).or_default().push(q);
    }
    for (track, mut qs) in by_track {
        qs.sort_unstable_by_key(|&q| (found[q].1.first, found[q].0.start));
        let mut next = 0usize;
        for (i, s) in tables[track as usize].1.iter().enumerate() {
            if i % 4096 == 4095 && cx.cancel.load(Ordering::Relaxed) {
                return Err(ReadError::Cancelled);
            }
            let i = i as u64;
            while let Some(&q) = qs.get(next) {
                let (c, r) = found[q];
                if r.first > i {
                    break;
                }
                let target = c.start;
                if s.offset.saturating_add(u64::from(s.size)) <= target && s.offset <= target {
                    // Échantillon suivant du morceau.
                    break;
                }
                other[q] = Some(i + 1);
                next += 1;
            }
            if next == qs.len() {
                break;
            }
        }
    }
    for ((c, r), o) in found.into_iter().zip(other) {
        let Some(at) = stco_at[c.track as usize].clone() else {
            continue;
        };
        let id = tables[c.track as usize].0;
        let other_id = tables[r.track as usize].0;
        let count = overlapping[c.track as usize];
        let _ = push_track(
            cx,
            &MP4_SAMPLE_OVERLAP,
            at,
            id,
            Some(c.first + 1),
            vec![
                ("other_track", Param::UInt(u64::from(other_id))),
                ("other_sample", Param::UInt(o.unwrap_or(r.first + 1))),
                ("count", Param::UInt(count)),
            ],
        );
    }
    Ok(())
}
