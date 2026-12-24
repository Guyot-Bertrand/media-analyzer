//! Ce que le MP4 déclare comparé à ce que le flux mesure (M8c, MP4.DECL.01 à 05) : famille `Mp4`,
//! sous-famille [`SubFamily::Declared`]. Les comparaisons se font pendant l'indexation, là où les
//! données sont déjà là (décision C3 de M8c) ; jamais de passe en plus sur le `mdat`.
//!
//! Points d'accès (MP4.DECL.01) : chaque échantillon vidéo indexé dont l'AU a été lue
//! ([`DeclSeen::rap`] `Some`) est comparé à son drapeau synchrone. La boîte qui déclare ce drapeau
//! est `stss` (MP4 non fragmenté ; `stbl` si `stss` est absente : tout est synchrone), sinon celle
//! que donne [`ma_bmff::Traf::flag_source`] (`trun`, `tfhd`, `trex`). Un `trex` est dans l'init :
//! son chemin (`moov/mvex/trex[k]`) et son offset sont ceux de l'init en vigueur, lu dans la même
//! ressource (variante HLS : octets virtuels de la variante ; fragment rouvert avec un init
//! désigné : l'init est la 1re partie de la variante d'un seul segment).
//!
//! Un message par (période, piste, message, `field`), avec le compte et la 1re occurrence
//! (`sample`, image) : un fMP4 de 40 000 fragments faux n'en lève qu'un.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use ma_bmff::{
    BoxPath, BoxTree, Finding, FlagSource, FourCc, Movie, SampleTables, SubFamily, Traf,
};
use ma_core::{MsgDef, Param, ParamKind, PictureType, Severity};
use ma_es::RapClass;

use super::index::BmffSample;
use crate::messages::{MP4_DECL_LIMIT, MP4_DECL_RAP_NOT_SYNC, MP4_DECL_SYNC_NOT_RAP};

/// Réglages des contrôles déclaré/mesuré.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeclaredOptions {
    /// Contrôles faits (vrai par défaut ; faux : mesure du surcoût seulement).
    pub enabled: bool,
    /// Écart toléré entre débit déclaré et mesuré, en % (de 1 à 100 ; 10 par défaut).
    pub bitrate_tolerance_pct: u8,
}

impl Default for DeclaredOptions {
    fn default() -> DeclaredOptions {
        DeclaredOptions {
            enabled: true,
            bitrate_tolerance_pct: 10,
        }
    }
}

/// Jeu de paramètres lu dans le flux (ou inséré depuis l'entrée, `inserted`) : sorte,
/// identifiant, octets (en-tête compris), offset dans le fichier.
#[allow(dead_code)] // Lu par les contrôles de la Tâche 5.
pub(crate) struct ParamSeen<'a> {
    pub kind: ParamKind,
    pub id: u8,
    pub bytes: &'a [u8],
    pub inserted: bool,
    pub offset: u64,
}

/// Ce que la passe garde d'un échantillon vidéo résolu, vidé vers le contrôleur par
/// `Pass::drain` (une fois l'image publiée).
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeclSeen {
    pub sample: BmffSample,
    /// Point d'accès mesuré ; `None` : non jugé (tête non lue, AU non trouvée, piste chiffrée).
    pub rap: Option<RapClass>,
    pub picture: PictureType,
    pub decode_idx: u32,
    /// Type de NAL de la 1re tranche de l'AU (0 sans AU).
    pub nal_type: u8,
    /// L'échantillon vient d'un fragment (sinon des tables du `moov`).
    pub in_fragment: bool,
}

/// Boîte qui déclare un drapeau : sorte, offset, chemin.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FlagBox {
    source: FlagSource,
    offset: u64,
    path: BoxPath,
}

/// Plage d'échantillons d'un `traf` dont le drapeau vient de la même boîte : 1er rang dans le
/// `traf`, sorte, offset, rang du `trun` (sorties `trun`). Le chemin n'est construit qu'à la
/// création d'un constat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Run {
    first: u32,
    source: FlagSource,
    offset: u64,
    trun: u32,
}

/// `traf` d'une vidéo indexée en attente de ses échantillons : numéro du fragment (à partir de
/// 1), segment de variante, rangs du `moof` et du `traf` (chemin `moof[m]/traf[t]`), nombre
/// d'échantillons, plages.
struct TrafDecl {
    fragment: u32,
    segment: Option<u32>,
    ranks: Option<(u32, u32)>,
    samples: u32,
    runs: Vec<Run>,
}

/// Plages gardées au plus, toutes pistes confondues. Seules les vidéos indexées en gardent, et
/// seulement pour leurs échantillons pas encore jugés (fenêtre de lecture anticipée et images
/// pas encore publiées, quelques milliers par piste) : la borne ne se touche que sur un fichier
/// forgé (un `trun` par échantillon sur des millions d'échantillons en attente). Au-delà, la
/// piste qui déborde n'a plus ses drapeaux de fragments contrôlés, ce que dit `mp4-decl-limit`
/// (avertissement, une fois par piste) ; ses points d'accès déjà jugés restent rapportés.
pub(crate) const MAX_RUNS: usize = 1 << 18;

/// `trex` dont le chemin est gardé au plus (tous inits confondus).
const MAX_TREX_PATHS: usize = 4096;

/// Suite des `traf` d'une vidéo et position dans le 1er.
#[derive(Default)]
struct TrafQueue {
    trafs: VecDeque<TrafDecl>,
    at: u32,
    /// Plages des `traf` de la file.
    runs: usize,
}

/// Boîte d'un échantillon de fragment retrouvée dans la file : plage, segment, rangs.
#[derive(Clone, Copy)]
struct Hit {
    run: Run,
    segment: Option<u32>,
    ranks: Option<(u32, u32)>,
}

impl TrafQueue {
    /// Boîte qui déclare le drapeau du prochain échantillon du fragment `fragment` (les `traf`
    /// des fragments précédents, sautés par la passe, sont lâchés : leurs plages sont ôtées de
    /// `queued`).
    fn next(&mut self, fragment: u32, queued: &mut usize) -> Option<Hit> {
        while let Some(t) = self.trafs.front() {
            if t.fragment < fragment || self.at >= t.samples {
                *queued = queued.saturating_sub(t.runs.len());
                self.runs = self.runs.saturating_sub(t.runs.len());
                self.trafs.pop_front();
                self.at = 0;
            } else {
                break;
            }
        }
        let t = self.trafs.front()?;
        if t.fragment != fragment {
            return None;
        }
        let i = self.at;
        self.at += 1;
        let k = t.runs.partition_point(|r| r.first <= i).checked_sub(1)?;
        Some(Hit {
            run: t.runs[k],
            segment: t.segment,
            ranks: t.ranks,
        })
    }
}

/// Constat agrégé : 1re occurrence et compte.
struct Agg {
    def: &'static MsgDef,
    severity: Severity,
    track: u32,
    at: FlagBox,
    segment: Option<u32>,
    measured: &'static str,
    sample: u32,
    decode_idx: u32,
    nal_type: u8,
    count: u64,
}

/// Contrôleur déclaré/mesuré d'une passe d'indexation (voir le module).
pub(crate) struct DeclaredChecker {
    opts: DeclaredOptions,
    /// Un `moov` a été lu (sans lui, tout appel est ignoré).
    movie: bool,
    /// Période de l'init en vigueur : celle du 1er fragment qui le suit pour un nouvel init
    /// (après la discontinuité qu'il ouvre), `None` tant que ce fragment n'est pas lu.
    #[allow(dead_code)] // Lu par les contrôles de la Tâche 5 (comparaison réamorcée par init).
    init_period: Option<u32>,
    /// Vidéos de l'init en vigueur : boîte qui déclare les drapeaux de leurs tables (`stss`, ou
    /// `stbl` sans `stss`).
    stss: HashMap<u32, FlagBox>,
    /// `trex` lus (tous inits) : offset ⇒ chemin.
    trex: HashMap<u64, BoxPath>,
    /// `traf` des vidéos indexées en attente de leurs échantillons.
    trafs: HashMap<u32, TrafQueue>,
    /// Plages gardées dans `trafs` (au plus [`MAX_RUNS`]).
    queued: usize,
    /// Pistes dont la file a débordé : drapeaux de fragments plus contrôlés.
    overflowed: HashSet<u32>,
    /// `mp4-decl-limit` des pistes débordées (un par piste), rendus par [`Self::finish`].
    limits: Vec<Finding>,
    /// Plus grand nombre de plages gardées par piste (mesure de la borne, tests).
    #[cfg(test)]
    peak: HashMap<u32, usize>,
    /// Constats par (période, piste, message, `field`).
    aggs: BTreeMap<(u32, u32, &'static str, &'static str), Agg>,
}

/// Fille de type `kind` du nœud `n`.
fn child(tree: &BoxTree, n: u32, kind: [u8; 4]) -> Option<u32> {
    tree.nodes[n as usize]
        .children
        .iter()
        .copied()
        .find(|&c| tree.nodes[c as usize].header.kind == kind)
}

/// Nom normatif d'un type d'image.
fn picture_name(p: PictureType) -> &'static str {
    match p {
        PictureType::I => "I",
        PictureType::P => "P",
        PictureType::B => "B",
    }
}

/// Nom normatif d'un point d'accès qui permet de démarrer le décodage sans reprise ; `None` pour
/// un point de reprise (`Recovery`, jamais jugé) et pour l'absence de point d'accès.
fn rap_name(r: RapClass) -> Option<&'static str> {
    match r {
        RapClass::Idr => Some("IDR"),
        RapClass::Cra => Some("CRA"),
        RapClass::Bla => Some("BLA"),
        RapClass::Intra { .. } => Some("I"),
        RapClass::None | RapClass::Recovery { .. } => None,
    }
}

impl DeclaredChecker {
    /// Contrôleur vide, construit avec les autres champs de la passe (aucun `moov` n'y est encore
    /// lu) ; sans [`Self::set_movie`], tout appel est ignoré.
    pub(crate) fn new(opts: DeclaredOptions) -> DeclaredChecker {
        DeclaredChecker {
            opts,
            movie: false,
            init_period: None,
            stss: HashMap::new(),
            trex: HashMap::new(),
            trafs: HashMap::new(),
            queued: 0,
            overflowed: HashSet::new(),
            limits: Vec::new(),
            #[cfg(test)]
            peak: HashMap::new(),
            aggs: BTreeMap::new(),
        }
    }

    fn on(&self) -> bool {
        self.opts.enabled && self.movie
    }

    /// Chaque `moov` lu, le 1er compris (période `Some(0)`), puis chaque nouvel init (`None` :
    /// période du 1er fragment qui le suit, voir [`Self::fragment_period`]) : boîte qui déclare
    /// les drapeaux des tables de chaque vidéo (`stss`, ou `stbl` sans `stss`), chemins des
    /// `trex`. Les points d'accès sont rangés sous la période de chaque échantillon
    /// (`BmffSample::period`).
    pub(crate) fn set_movie(&mut self, tree: &BoxTree, movie: &Movie, period: Option<u32>) {
        if !self.opts.enabled {
            return;
        }
        self.init_period = period;
        self.movie = true;
        self.stss.clear();
        for t in movie.tracks.iter().filter(|t| &t.handler == b"vide") {
            if t.node as usize >= tree.nodes.len() {
                continue;
            }
            let stbl = child(tree, t.node, *b"mdia")
                .and_then(|n| child(tree, n, *b"minf"))
                .and_then(|n| child(tree, n, *b"stbl"));
            let Some(stbl) = stbl else {
                continue;
            };
            let (source, node) = match child(tree, stbl, *b"stss") {
                Some(n) => (FlagSource::Stss, n),
                None => (FlagSource::NoStss, stbl),
            };
            self.stss.insert(
                t.track_id,
                FlagBox {
                    source,
                    offset: tree.nodes[node as usize].header.offset,
                    path: tree.path_of(node),
                },
            );
        }
        for x in movie.extends.iter().flat_map(|e| &e.trex) {
            if self.trex.len() >= MAX_TREX_PATHS {
                break;
            }
            if let Some(n) = tree.node_starting_at(x.offset) {
                self.trex.insert(x.offset, tree.path_of(n));
            }
        }
    }

    /// Période du fragment lu (après la discontinuité qu'il franchit) : celle d'un nouvel init
    /// qui le précède.
    pub(crate) fn fragment_period(&mut self, period: u32) {
        self.init_period.get_or_insert(period);
    }

    /// Chemin de la boîte de `hit`.
    fn path_of(&self, hit: &Hit) -> BoxPath {
        let traf = |extra: Option<(FourCc, u32)>| {
            let mut p = Vec::new();
            if let Some((m, t)) = hit.ranks {
                p.push((*b"moof", m));
                p.push((*b"traf", t));
            }
            p.extend(extra);
            BoxPath(p)
        };
        match hit.run.source {
            FlagSource::TrunSample | FlagSource::TrunFirst => traf(Some((*b"trun", hit.run.trun))),
            FlagSource::Tfhd => traf(Some((*b"tfhd", 0))),
            FlagSource::Trex => self.trex.get(&hit.run.offset).cloned().unwrap_or_default(),
            FlagSource::Stss | FlagSource::NoStss => traf(None),
        }
    }

    /// Échantillon vidéo indexé de la piste `track` : point d'accès mesuré `s.rap` contre le
    /// drapeau synchrone déclaré (voir le module).
    pub(crate) fn video_sample(&mut self, track: u32, s: &DeclSeen) {
        if !self.on() {
            return;
        }
        let hit = if s.in_fragment && !self.overflowed.contains(&track) {
            let q = self.trafs.entry(track).or_default();
            q.next(s.sample.chunk_or_fragment, &mut self.queued)
        } else {
            None
        };
        let Some(rap) = s.rap else {
            return;
        };
        let sync = s.sample.sync();
        let (def, severity, measured) = match (sync, rap) {
            (true, RapClass::None) => (
                &MP4_DECL_SYNC_NOT_RAP,
                Severity::Error,
                picture_name(s.picture),
            ),
            (false, r) => match rap_name(r) {
                Some(name) => (&MP4_DECL_RAP_NOT_SYNC, Severity::Warning, name),
                None => return,
            },
            (true, _) => return,
        };
        let (source, offset, segment) = match (&hit, s.in_fragment) {
            (Some(h), _) => (h.run.source, h.run.offset, h.segment),
            (None, false) => match self.stss.get(&track) {
                Some(b) => (b.source, b.offset, None),
                None => return,
            },
            (None, true) => return,
        };
        let key = (s.sample.period, track, def.id, source.name());
        if let Some(a) = self.aggs.get_mut(&key) {
            a.count += 1;
            return;
        }
        let path = match &hit {
            Some(h) => self.path_of(h),
            None => self
                .stss
                .get(&track)
                .map(|b| b.path.clone())
                .unwrap_or_default(),
        };
        self.aggs.insert(
            key,
            Agg {
                def,
                severity,
                track,
                at: FlagBox {
                    source,
                    offset,
                    path,
                },
                segment,
                measured,
                sample: s.sample.sample,
                decode_idx: s.decode_idx,
                nal_type: s.nal_type,
                count: 1,
            },
        );
    }

    /// Jeu de paramètres vu dans le flux de la piste `track` (entrée `entry`) : Tâche 5.
    pub(crate) fn param_set(&mut self, track: u32, entry: u32, p: &ParamSeen<'_>) {
        if !self.on() {
            return;
        }
        let _ = (track, entry, p);
    }

    /// MP4 non fragmenté : contrôles des tables complètes (Tâches 5 à 7).
    pub(crate) fn tables(&mut self, pairs: &[(u32, &SampleTables)]) -> Vec<(Finding, Option<u32>)> {
        if !self.on() {
            return Vec::new();
        }
        let _ = pairs;
        Vec::new()
    }

    /// `traf` `t` du fragment numéro `fragment` (à partir de 1, segment `segment`) versé à une
    /// vidéo indexée (ni détachée ni finie : `push_trafs`), avant la résolution de ses
    /// échantillons : boîte qui déclare le drapeau de chacun, par plages. Au-delà de
    /// [`MAX_RUNS`] plages gardées, la piste n'est plus contrôlée (voir [`MAX_RUNS`]).
    pub(crate) fn traf(&mut self, fragment: u32, segment: Option<u32>, t: &Traf) {
        if !self.on() || t.samples.is_empty() || self.overflowed.contains(&t.track_id) {
            return;
        }
        let mut runs: Vec<Run> = Vec::new();
        for (i, s) in (0u32..).zip(&t.samples) {
            let (source, offset) = t.flag_source(i);
            if runs
                .last()
                .is_some_and(|r| r.source == source && r.offset == offset)
            {
                continue;
            }
            runs.push(Run {
                first: i,
                source,
                offset,
                trun: s.chunk.saturating_sub(1),
            });
        }
        let ranks = match t.flag_decl.traf_path().0.as_slice() {
            [(_, m), (_, k)] => Some((*m, *k)),
            _ => None,
        };
        if self.queued + runs.len() > MAX_RUNS {
            self.overflowed.insert(t.track_id);
            self.drop_track(t.track_id);
            // Limite atteinte : un avertissement par piste, sur la boîte qui déclare les drapeaux
            // du 1er échantillon du `traf` de trop.
            let hit = Hit {
                run: runs[0],
                segment,
                ranks,
            };
            let mut f = Finding::new(
                &MP4_DECL_LIMIT,
                Severity::Warning,
                SubFamily::Declared,
                hit.run.offset,
                self.path_of(&hit),
            )
            .param("track", Param::UInt(u64::from(t.track_id)))
            .param("limit", Param::UInt(MAX_RUNS as u64));
            f.track = Some(t.track_id);
            f.segment = segment;
            self.limits.push(f);
            return;
        }
        self.queued += runs.len();
        let q = self.trafs.entry(t.track_id).or_default();
        q.runs += runs.len();
        q.trafs.push_back(TrafDecl {
            fragment,
            segment,
            ranks,
            samples: u32::try_from(t.samples.len()).unwrap_or(u32::MAX),
            runs,
        });
        #[cfg(test)]
        {
            let p = self.peak.entry(t.track_id).or_default();
            *p = (*p).max(q.runs);
        }
    }

    /// Vidéo finie (ou détachée sans retour) : sa file est lâchée.
    pub(crate) fn drop_track(&mut self, track: u32) {
        if let Some(q) = self.trafs.remove(&track) {
            self.queued = self.queued.saturating_sub(q.runs);
        }
    }

    /// Plus grand nombre de plages gardées par piste (tests).
    #[cfg(test)]
    pub(crate) fn peaks(&self) -> HashMap<u32, usize> {
        self.peak.clone()
    }

    /// Fin de l'indexation : constats agrégés (un par période, piste, message, `field`) ;
    /// `complete` faux (indexation arrêtée ou annulée) : aucun contrôle d'agrégat d'un fMP4.
    pub(crate) fn finish(&mut self, complete: bool) -> Vec<(Finding, Option<u32>)> {
        let _ = complete;
        self.trafs.clear();
        self.queued = 0;
        let limits: Vec<(Finding, Option<u32>)> = std::mem::take(&mut self.limits)
            .into_iter()
            .map(|f| (f, None))
            .collect();
        limits
            .into_iter()
            .chain(std::mem::take(&mut self.aggs).into_values().map(|a| {
                let mut f = Finding::new(
                    a.def,
                    a.severity,
                    SubFamily::Declared,
                    a.at.offset,
                    a.at.path,
                )
                .param("track", Param::UInt(u64::from(a.track)))
                .param("field", Param::Text(a.at.source.name().to_owned()))
                .param(
                    "declared",
                    Param::Text(if a.def.id == MP4_DECL_SYNC_NOT_RAP.id {
                        "sync".to_owned()
                    } else {
                        "non-sync".to_owned()
                    }),
                )
                .param("measured", Param::Text(a.measured.to_owned()))
                .param("sample", Param::UInt(u64::from(a.sample)))
                .param("count", Param::UInt(a.count));
                if a.def.id == MP4_DECL_SYNC_NOT_RAP.id {
                    f = f.param("nal_type", Param::UInt(u64::from(a.nal_type)));
                }
                f.track = Some(a.track);
                f.sample = Some(u64::from(a.sample));
                f.segment = a.segment;
                (f, Some(a.decode_idx))
            }))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use ma_bmff::{FlagDecl, Sample};
    use ma_core::Codec;
    use ma_store::{StoreOptions, Workspace};
    use ma_testkit::bmff::{
        DefaultsIn, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, build, es_samples,
    };
    use ma_testkit::{annexb_units, corpus_file};

    use super::*;
    use crate::{FsResolver, Location, Registry};

    /// `traf` d'un échantillon synchrone de la piste `track`, sans boîte de drapeaux connue.
    fn one_sample_traf(track: u32) -> Traf {
        Traf {
            track_id: track,
            tfdt: None,
            entry: 1,
            samples: vec![Sample {
                offset: 0,
                size: 1,
                dts: 0,
                cts_offset: 0,
                duration: 1,
                sync: true,
                entry: 1,
                chunk: 1,
            }],
            flag_decl: FlagDecl::default(),
        }
    }

    /// Plages gardées au plus [`MAX_RUNS`], toutes pistes : la piste qui déborde n'est plus
    /// contrôlée et sa file est lâchée ; les autres continuent.
    #[test]
    fn queued_runs_total_is_capped() {
        let mut c = DeclaredChecker::new(DeclaredOptions::default());
        c.movie = true;
        c.traf(1, None, &one_sample_traf(2));
        for k in 0..u32::try_from(MAX_RUNS).unwrap() + 8 {
            c.traf(k + 2, None, &one_sample_traf(1));
            assert!(c.queued <= MAX_RUNS, "{} plages gardées", c.queued);
        }
        assert!(c.overflowed.contains(&1));
        assert!(!c.trafs.contains_key(&1));
        assert_eq!(c.queued, 1, "seule la plage de la piste 2 reste");
        // La piste débordée n'est plus jugée ; l'autre l'est toujours.
        let seen = |track_sample: u32, fragment: u32| DeclSeen {
            sample: BmffSample {
                offset: 0,
                size: 1,
                sample: track_sample,
                dts_raw: 0,
                cts_offset: 0,
                period: 0,
                chunk_or_fragment: fragment,
                flags: BmffSample::SYNC,
            },
            rap: Some(RapClass::None),
            picture: PictureType::P,
            decode_idx: track_sample - 1,
            nal_type: 1,
            in_fragment: true,
        };
        c.video_sample(1, &seen(1, 2));
        c.video_sample(2, &seen(1, 1));
        // Une piste débordée ne regarde plus ses `traf` (et ne redit pas sa limite).
        c.traf(u32::MAX, None, &one_sample_traf(1));
        assert_eq!(c.queued, 1);
        let out = c.finish(false);
        let limits: Vec<&Finding> = out
            .iter()
            .map(|(f, _)| f)
            .filter(|f| f.def.id == "mp4-decl-limit")
            .collect();
        assert_eq!(limits.len(), 1, "{out:#?}");
        let l = limits[0];
        assert_eq!(
            (l.severity, l.sub, l.track),
            (Severity::Warning, SubFamily::Declared, Some(1))
        );
        assert_eq!(
            l.params,
            vec![
                ("track", Param::UInt(1)),
                ("limit", Param::UInt(MAX_RUNS as u64))
            ]
        );
        let judged: Vec<Option<u32>> = out
            .iter()
            .filter(|(f, _)| f.def.id == "mp4-decl-sync-not-rap")
            .map(|(f, _)| f.track)
            .collect();
        assert_eq!(judged, vec![Some(2)]);
    }

    /// `es_h264` aux unités coupées à 200 octets.
    fn short_h264() -> Vec<u8> {
        let es = std::fs::read(corpus_file("es_h264")).unwrap();
        let mut short = Vec::new();
        for (_, u) in annexb_units(&es, true) {
            short.extend([0, 0, 0, 1]);
            short.extend(&u[..u.len().min(200)]);
        }
        short
    }

    /// fMP4 forgé : vidéo H.264 indexée (piste 1) et vidéo `vp09` non lue (piste 2, listée sans
    /// index), 2 000 fragments d'un échantillon chacune, drapeaux par échantillon dans les
    /// `trun`. Les `traf` de la piste 2 ne sont jamais gardés.
    #[test]
    fn unindexed_video_trafs_never_queued() {
        const N: usize = 2_000;
        let (config, base) = es_samples(&short_h264(), Codec::H264, 4, 3600);
        let video: Vec<SampleSpec> = base.iter().cycle().take(N).cloned().collect();
        let other: Vec<SampleSpec> = (0..N)
            .map(|k| SampleSpec {
                data: vec![0; 16],
                duration: 3600,
                cts: 0,
                sync: k % 2 == 0,
                entry: 1,
            })
            .collect();
        let track = |id: u32, entry: SampleEntrySpec, samples: Vec<SampleSpec>, ls: u8| TrackSpec {
            track_id: id,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![entry],
            samples,
            edits: Vec::new(),
            length_size: ls,
        };
        let bytes = build(&Mp4Spec {
            ftyp: Some((*b"iso6", vec![*b"iso6"])),
            movie_timescale: 1000,
            tracks: vec![
                track(
                    1,
                    SampleEntrySpec::Avc {
                        config,
                        width: 1280,
                        height: 720,
                    },
                    video,
                    4,
                ),
                track(
                    2,
                    SampleEntrySpec::Raw {
                        fourcc: *b"vp09",
                        body: vec![0; 78],
                    },
                    other,
                    0,
                ),
            ],
            layout: Layout::Fragmented {
                samples_per_fragment: 1,
                sidx: false,
                styp: None,
                tfdt: true,
                one_track_per_fragment: false,
                defaults_in: DefaultsIn::Trun,
            },
            co64: false,
            stz2: false,
            emsg: Vec::new(),
            pssh: Vec::new(),
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forged.mp4");
        std::fs::write(&path, bytes).unwrap();
        let m = Registry::mvp()
            .open(
                Location::File(path),
                Arc::new(FsResolver),
                &Arc::new(Workspace::temporary().unwrap()),
                StoreOptions::default(),
            )
            .unwrap();
        let t0 = Instant::now();
        while m.index_end().is_none() {
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "indexation sans fin"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        m.index_end().unwrap().unwrap();
        let index = m.bmff().unwrap().index();
        assert_eq!(index.declared_peak(2), 0, "piste non indexée gardée");
        let peak = index.declared_peak(1);
        assert!(peak > 0 && peak < N, "{peak} plages gardées pour la vidéo");
    }
}
