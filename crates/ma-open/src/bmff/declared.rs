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

use std::collections::{BTreeMap, HashMap, VecDeque};

use ma_bmff::{BoxPath, BoxTree, Finding, FlagSource, Fragment, Movie, SampleTables, SubFamily};
use ma_core::{MsgDef, Param, ParamKind, PictureType, Severity};
use ma_es::RapClass;

use super::index::BmffSample;
use crate::messages::{MP4_DECL_RAP_NOT_SYNC, MP4_DECL_SYNC_NOT_RAP};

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

/// `traf` d'une vidéo en attente de ses échantillons : numéro du fragment (à partir de 1),
/// nombre d'échantillons, plages (1er rang dans le `traf`, boîte qui déclare).
struct TrafDecl {
    fragment: u32,
    samples: u32,
    runs: Vec<(u32, FlagBox)>,
}

/// `traf` en attente gardés au plus par piste (une vidéo détachée n'en consomme plus : les plus
/// anciens sont lâchés).
const MAX_TRAFS: usize = 1 << 16;

/// Suite des `traf` d'une vidéo et position dans le 1er.
#[derive(Default)]
struct TrafQueue {
    trafs: VecDeque<TrafDecl>,
    at: u32,
}

impl TrafQueue {
    /// Boîte qui déclare le drapeau du prochain échantillon du fragment `fragment` (les `traf`
    /// des fragments précédents, sautés par la passe, sont lâchés).
    fn next(&mut self, fragment: u32) -> Option<FlagBox> {
        while let Some(t) = self.trafs.front() {
            if t.fragment < fragment || self.at >= t.samples {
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
        let k = t.runs.partition_point(|r| r.0 <= i).checked_sub(1)?;
        Some(t.runs[k].1.clone())
    }
}

/// Constat agrégé : 1re occurrence et compte.
struct Agg {
    def: &'static MsgDef,
    severity: Severity,
    track: u32,
    at: FlagBox,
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
    /// Vidéos de l'init en vigueur : boîte qui déclare les drapeaux de leurs tables (`stss`, ou
    /// `stbl` sans `stss`).
    stss: HashMap<u32, FlagBox>,
    /// `trex` de l'init en vigueur : offset ⇒ chemin.
    trex: HashMap<u64, BoxPath>,
    /// `traf` des vidéos en attente de leurs échantillons.
    trafs: HashMap<u32, TrafQueue>,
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
            stss: HashMap::new(),
            trex: HashMap::new(),
            trafs: HashMap::new(),
            aggs: BTreeMap::new(),
        }
    }

    fn on(&self) -> bool {
        self.opts.enabled && self.movie
    }

    /// Chaque `moov` lu, le 1er compris (période 0), puis chaque nouvel init : boîte qui déclare
    /// les drapeaux des tables de chaque vidéo (`stss`, ou `stbl` sans `stss`), chemins des
    /// `trex` ; les comparaisons suivantes sont rangées sous `period` (points d'accès : période
    /// de chaque échantillon, `BmffSample::period`).
    pub(crate) fn set_movie(&mut self, tree: &BoxTree, movie: &Movie, period: u32) {
        if !self.opts.enabled {
            return;
        }
        let _ = period;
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
        self.trex.clear();
        for x in movie.extends.iter().flat_map(|e| &e.trex) {
            if let Some(n) = tree.node_starting_at(x.offset) {
                self.trex.insert(x.offset, tree.path_of(n));
            }
        }
    }

    /// Échantillon vidéo indexé de la piste `track` : point d'accès mesuré `s.rap` contre le
    /// drapeau synchrone déclaré (voir le module).
    pub(crate) fn video_sample(&mut self, track: u32, s: &DeclSeen) {
        if !self.on() {
            return;
        }
        let at = if s.in_fragment {
            let q = self.trafs.entry(track).or_default();
            q.next(s.sample.chunk_or_fragment)
        } else {
            self.stss.get(&track).cloned()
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
        let Some(at) = at else {
            return;
        };
        let key = (s.sample.period, track, def.id, at.source.name());
        self.aggs
            .entry(key)
            .and_modify(|a| a.count += 1)
            .or_insert(Agg {
                def,
                severity,
                track,
                at,
                measured,
                sample: s.sample.sample,
                decode_idx: s.decode_idx,
                nal_type: s.nal_type,
                count: 1,
            });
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

    /// Range, avant la résolution de ses échantillons, la boîte qui déclare les drapeaux de
    /// chaque échantillon de chaque `traf` vidéo de `f` (par plages).
    pub(crate) fn fragment(&mut self, f: &Fragment) {
        if !self.on() {
            return;
        }
        let number = f.index.saturating_add(1);
        for t in &f.trafs {
            if !self.stss.contains_key(&t.track_id) || t.samples.is_empty() {
                continue;
            }
            let mut runs: Vec<(u32, FlagBox)> = Vec::new();
            for (i, s) in (0u32..).zip(&t.samples) {
                let (source, offset) = t.flag_source(i);
                if runs
                    .last()
                    .is_some_and(|r| r.1.source == source && r.1.offset == offset)
                {
                    continue;
                }
                let mut path = t.flag_decl.traf_path().clone();
                match source {
                    FlagSource::TrunSample | FlagSource::TrunFirst => {
                        path.0.push((*b"trun", s.chunk.saturating_sub(1)));
                    }
                    FlagSource::Tfhd => path.0.push((*b"tfhd", 0)),
                    FlagSource::Trex => {
                        path = self.trex.get(&offset).cloned().unwrap_or_default();
                    }
                    FlagSource::Stss | FlagSource::NoStss => {}
                }
                runs.push((
                    i,
                    FlagBox {
                        source,
                        offset,
                        path,
                    },
                ));
            }
            let q = self.trafs.entry(t.track_id).or_default();
            if q.trafs.len() >= MAX_TRAFS {
                q.trafs.pop_front();
                q.at = 0;
            }
            q.trafs.push_back(TrafDecl {
                fragment: number,
                samples: u32::try_from(t.samples.len()).unwrap_or(u32::MAX),
                runs,
            });
        }
    }

    /// Fin de l'indexation : constats agrégés (un par période, piste, message, `field`) ;
    /// `complete` faux (indexation arrêtée ou annulée) : aucun contrôle d'agrégat d'un fMP4.
    pub(crate) fn finish(&mut self, complete: bool) -> Vec<(Finding, Option<u32>)> {
        let _ = complete;
        self.trafs.clear();
        std::mem::take(&mut self.aggs)
            .into_values()
            .map(|a| {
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
                (f, Some(a.decode_idx))
            })
            .collect()
    }
}
