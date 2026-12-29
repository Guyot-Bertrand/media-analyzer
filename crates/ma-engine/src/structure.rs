//! Arbre de structure d'un média et état agrégé de ses nœuds (STRUCT.TREE.07).
//!
//! - **Arbre** : TS ⇒ racine `ts`, puis `pat`, `cat` (CAT vue), `sdt` (un service ou un message
//!   sur son PID), un nœud `prog:<n>` par programme de la PAT et, dessous, un nœud `pid:<pid>`
//!   par flux de sa PMT ; ES brut ⇒ racine `video:<piste>` ; autre format ⇒ racine `file`.
//! - **Compteurs** (`Store::message_counts_by_node` sous `RunScope::Current`, sans parcours des
//!   messages) : un flux compte les messages de son PID ; un programme, ceux de ses flux, de son
//!   PID de PMT, de son PID de PCR, et ceux qui citent son numéro, chaque couple `(pid, program)`
//!   une seule fois ; `pat`, `cat`, `sdt` ceux de leur PID ; la racine, tout le rapport.
//! - **Indicateurs TR 101 290** (`Store::tr_states` de l'analyse TR courante) : un indicateur en
//!   `Error` ou `Warning` donne cet état au nœud qu'il vise (PID et programme cités) et à ses
//!   ancêtres ; il ne change pas les compteurs, qui comptent les occurrences enregistrées en
//!   messages. Une ligne qui cite un programme dont le PID n'est plus membre dans la structure
//!   courante (clé périmée : PMT changée depuis) est ignorée.
//! - **État** : voir [`NodeState`] ; `Pending` tant que l'index n'est pas complet.

use std::collections::BTreeSet;

use ma_core::{IndicatorState, UnitKind};
use ma_open::{FormatKind, MediaFile, VideoTrack};
use ma_store::{MessageFilter, NodeCounts, ReadLane, RunKind, TrStateRow};
use ma_ts::{AudioKind, EsInfo, Program, StreamKind, TsStructure};

use crate::api::{
    ApiError, AudioCodecName, NodeKind, NodeState, RootInfo, StreamAnalysisName, StreamKindName,
    Structure, StructureNode,
};
use crate::convert;

const PID_PAT: u16 = 0x0000;
const PID_CAT: u16 = 0x0001;
const PID_SDT: u16 = 0x0011;

/// Ce que lit la requête `structure`, avant assemblage.
pub(crate) struct Inputs {
    pub format: FormatKind,
    /// Structure d'un TS et sa génération.
    pub ts: Option<(TsStructure, u32)>,
    pub videos: Vec<VideoTrack>,
    pub counts: Vec<NodeCounts>,
    pub tr: Vec<TrStateRow>,
    /// Index complet.
    pub indexed: bool,
}

/// Erreurs et avertissements d'un nœud, et les indicateurs qui le visent.
#[derive(Default, Clone, Copy)]
struct Tally {
    errors: u64,
    warnings: u64,
    tr_error: bool,
    tr_warning: bool,
}

impl Tally {
    fn add_counts(&mut self, c: &NodeCounts) {
        self.errors += c.errors;
        self.warnings += c.warnings;
    }

    fn add_state(&mut self, s: IndicatorState) {
        match s {
            IndicatorState::Error => self.tr_error = true,
            IndicatorState::Warning => self.tr_warning = true,
            _ => {}
        }
    }

    fn sum<'a>(counts: impl Iterator<Item = &'a NodeCounts>) -> Tally {
        let mut t = Tally::default();
        for c in counts {
            t.add_counts(c);
        }
        t
    }
}

fn node(
    id: String,
    kind: NodeKind,
    t: Tally,
    children: Vec<StructureNode>,
    indexed: bool,
) -> StructureNode {
    let child = |s: NodeState| children.iter().any(|c| c.state == s);
    let state = if t.errors > 0 || t.tr_error || child(NodeState::Error) {
        NodeState::Error
    } else if t.warnings > 0 || t.tr_warning || child(NodeState::Warning) {
        NodeState::Warning
    } else if indexed {
        NodeState::Ok
    } else {
        NodeState::Pending
    };
    StructureNode {
        id,
        kind,
        state,
        errors: t.errors,
        warnings: t.warnings,
        children,
    }
}

/// PID qui appartiennent au programme : ses flux, sa PMT, son PCR.
fn members(p: &Program) -> BTreeSet<u16> {
    let mut pids: BTreeSet<u16> = p.streams.iter().map(|s| s.pid).collect();
    pids.insert(p.pmt_pid);
    pids.extend(p.pcr_pid);
    pids
}

/// Ligne d'état qui n'est pas périmée : le programme qu'elle cite existe et, si elle cite aussi
/// un PID, ce PID en est membre.
fn is_current(row: &TrStateRow, programs: &[(u16, BTreeSet<u16>)]) -> bool {
    let Some(number) = row.program else {
        return true;
    };
    programs
        .iter()
        .find(|(n, _)| *n == number)
        .is_some_and(|(_, pids)| row.pid.is_none_or(|pid| pids.contains(&pid)))
}

/// Lignes d'état TR qui ne sont pas périmées dans la structure `ts` (voir [`is_current`]) ; sans
/// structure de TS, toutes. Les lignes sans programme (1.1, 1.2, PID hors programme) sont gardées.
pub(crate) fn current_states(rows: Vec<TrStateRow>, ts: Option<&TsStructure>) -> Vec<TrStateRow> {
    let Some(s) = ts else {
        return rows;
    };
    let programs: Vec<(u16, BTreeSet<u16>)> =
        s.programs.iter().map(|p| (p.number, members(p))).collect();
    rows.into_iter()
        .filter(|r| is_current(r, &programs))
        .collect()
}

pub(crate) fn stream_kind(k: StreamKind) -> StreamKindName {
    match k {
        StreamKind::Video(_) => StreamKindName::Video,
        StreamKind::Audio(None) => StreamKindName::Audio { codec: None },
        StreamKind::Audio(Some(a)) => StreamKindName::Audio {
            codec: Some(match a {
                AudioKind::Aac => AudioCodecName::AacAdts,
                AudioKind::AacLatm => AudioCodecName::AacLatm,
                AudioKind::Ac3 => AudioCodecName::Ac3,
                AudioKind::Eac3 => AudioCodecName::Eac3,
                AudioKind::Ac4 => AudioCodecName::Ac4,
                AudioKind::Mpeg => AudioCodecName::MpegAudio,
            }),
        },
        StreamKind::Subtitles => StreamKindName::Subtitles,
        StreamKind::Teletext => StreamKindName::Teletext,
        StreamKind::Scte35 => StreamKindName::Scte35,
        StreamKind::Data => StreamKindName::Data,
    }
}

/// Ce que le moteur analyse du flux `es` : piste vidéo indexée (`indexed` : le flux est une piste
/// de l'index), sinon l'unité que découpe l'extraction des pistes (`ma_ts::stream_unit`, même
/// règle) : trames audio, ou transport seul (PES, sections).
fn stream_analysis(es: &EsInfo, indexed: bool) -> StreamAnalysisName {
    if indexed {
        return StreamAnalysisName::Indexed;
    }
    match ma_ts::stream_unit(es.kind, es.stream_type) {
        Some(UnitKind::AudioFrame) => StreamAnalysisName::Frames,
        _ => StreamAnalysisName::Transport,
    }
}

struct TsTree<'a> {
    inputs: &'a Inputs,
    /// Lignes d'état non périmées.
    tr: Vec<&'a TrStateRow>,
}

impl TsTree<'_> {
    /// Messages et indicateurs d'un PID hors programme (`pat`, `cat`, `sdt`).
    fn pid_tally(&self, pid: u16) -> Tally {
        let mut t = Tally::sum(self.inputs.counts.iter().filter(|c| c.pid == Some(pid)));
        for row in self.tr.iter().filter(|r| r.pid == Some(pid)) {
            t.add_state(row.state);
        }
        t
    }

    fn stream(&self, program: u16, es: &EsInfo) -> StructureNode {
        let mut t = Tally::sum(self.inputs.counts.iter().filter(|c| c.pid == Some(es.pid)));
        for row in self
            .tr
            .iter()
            .filter(|r| r.pid == Some(es.pid) && r.program.is_none_or(|n| n == program))
        {
            t.add_state(row.state);
        }
        let codec = match es.kind {
            StreamKind::Video(Some(c)) => Some(convert::codec(c)),
            _ => None,
        };
        let video = (es.analysed && self.inputs.videos.iter().any(|v| v.id == u32::from(es.pid)))
            .then_some(u32::from(es.pid));
        let analysis = stream_analysis(es, video.is_some());
        let kind = NodeKind::Stream {
            pid: es.pid,
            stream_type: es.stream_type,
            kind: stream_kind(es.kind),
            codec,
            carries_pcr: es.carries_pcr,
            // Cohérent avec `analysis` : analysé (au sens du contrat) = piste vidéo de l'index.
            analyzed: video.is_some(),
            video,
            analysis,
        };
        node(
            format!("pid:{}", es.pid),
            kind,
            t,
            Vec::new(),
            self.inputs.indexed,
        )
    }

    fn program(&self, p: &Program) -> StructureNode {
        let pids = members(p);
        let mine = |pid: Option<u16>, program: Option<u16>| {
            program == Some(p.number) || pid.is_some_and(|pid| pids.contains(&pid))
        };
        let mut t = Tally::sum(self.inputs.counts.iter().filter(|c| mine(c.pid, c.program)));
        // Les lignes des flux remontent par leurs nœuds ; ici, celles du programme lui-même
        // (sans PID, ou sur sa PMT ou son PCR dédié).
        let own = |pid: Option<u16>| pid.is_none_or(|pid| p.streams.iter().all(|s| s.pid != pid));
        for row in self.tr.iter().filter(|r| {
            own(r.pid)
                && (r.program == Some(p.number)
                    || (r.program.is_none() && r.pid.is_some_and(|pid| pids.contains(&pid))))
        }) {
            t.add_state(row.state);
        }
        let children = p
            .streams
            .iter()
            .map(|es| self.stream(p.number, es))
            .collect();
        let kind = NodeKind::Program {
            program: p.number,
            pmt_pid: p.pmt_pid,
            pcr_pid: p.pcr_pid,
            service_name: p.service.as_ref().map(|s| s.name.clone()),
            provider: p.service.as_ref().map(|s| s.provider.clone()),
        };
        node(
            format!("prog:{}", p.number),
            kind,
            t,
            children,
            self.inputs.indexed,
        )
    }

    fn root(&self, s: &TsStructure) -> StructureNode {
        let indexed = self.inputs.indexed;
        let mut children = vec![node(
            "pat".into(),
            NodeKind::Pat,
            self.pid_tally(PID_PAT),
            Vec::new(),
            indexed,
        )];
        if s.has_cat {
            children.push(node(
                "cat".into(),
                NodeKind::Cat,
                self.pid_tally(PID_CAT),
                Vec::new(),
                indexed,
            ));
        }
        let sdt = self.pid_tally(PID_SDT);
        // La structure ne dit pas si une SDT a été vue : le nœud est montré s'il a un service ou
        // quelque chose à signaler sur son PID.
        let show_sdt = s.programs.iter().any(|p| p.service.is_some())
            || sdt.errors + sdt.warnings > 0
            || sdt.tr_error
            || sdt.tr_warning;
        if show_sdt {
            children.push(node("sdt".into(), NodeKind::Sdt, sdt, Vec::new(), indexed));
        }
        children.extend(s.programs.iter().map(|p| self.program(p)));
        let mut t = Tally::sum(self.inputs.counts.iter());
        for row in &self.tr {
            t.add_state(row.state);
        }
        let kind = NodeKind::TransportStream {
            ts_id: s.ts_id,
            packet_size: u16::try_from(s.format.size()).unwrap_or(u16::MAX),
        };
        node("ts".into(), kind, t, children, indexed)
    }
}

/// Lit la structure, les compteurs et les états TR du média (voie des requêtes de l'écran), puis
/// assemble l'arbre.
///
/// # Errors
/// Celles de la base (`convert::store_error`).
pub(crate) fn read(media: &dyn MediaFile) -> Result<Structure, ApiError> {
    read_on(media, ReadLane::Query)
}

/// [`read`], la base lue sur la voie `lane` (export d'une vue : `ReadLane::Analysis`).
///
/// # Errors
/// Celles de la base (`convert::store_error`).
pub(crate) fn read_on(media: &dyn MediaFile, lane: ReadLane) -> Result<Structure, ApiError> {
    // Avancement lu avant la structure et la base : un index complet a tout publié.
    let indexed = media.progress().complete;
    let ts = media.ts_structure();
    let store = media.store();
    // Variante d'un manifeste (M8a) : les messages du manifeste recopiés dans sa base (analyse
    // `Manifest`) colorent les nœuds du manifeste, jamais le sous-arbre du TS.
    let filter = if media.ott().is_some() {
        let mut runs = vec![0];
        runs.extend(
            [RunKind::Tr, RunKind::Bitrate, RunKind::Syntax]
                .into_iter()
                .filter_map(|k| store.current_run(k)),
        );
        runs.extend(store.current_track_runs());
        MessageFilter {
            runs: ma_store::RunScope::Only(runs),
            ..MessageFilter::default()
        }
    } else {
        MessageFilter::default()
    };
    let counts = store
        .message_counts_by_node_on(lane, &filter)
        .map_err(|e| convert::store_error(&e))?;
    // MP4 (M8b) : racine `bmff`, film et pistes ; compteurs des pistes par `messages.track`.
    if let Some(b) = media.bmff() {
        let tracks = store
            .message_counts_by_track(&filter)
            .map_err(|e| convert::store_error(&e))?;
        return Ok(bmff_tree(media, b, &counts, &tracks, indexed));
    }
    let tr = match store.current_run(RunKind::Tr) {
        Some(run) => store
            .tr_states_on(lane, run)
            .map_err(|e| convert::store_error(&e))?,
        None => Vec::new(),
    };
    Ok(build(&Inputs {
        format: media.format(),
        ts,
        videos: media.videos(),
        counts,
        tr,
        indexed,
    }))
}

/// Nœud `track:<id>` d'un MP4 : déclaration (`info`, absente pour un fragment seul),
/// décomptes relevés, vidéo indexée, compteurs des messages de la piste.
fn mp4_track(
    s: &ma_open::BmffStructure,
    (videos, tracks): (&[u32], &[ma_store::TrackCounts]),
    id: u32,
    info: Option<&ma_open::TrackInfo>,
    indexed: bool,
) -> StructureNode {
    let stats = s.stats_of(id).copied();
    let mut t = Tally::default();
    if let Some(c) = tracks.iter().find(|c| c.track == id) {
        t.errors = c.errors;
        t.warnings = c.warnings;
    }
    node(
        format!("track:{id}"),
        NodeKind::Track {
            track_id: id,
            handler: info.map_or_else(String::new, |t| ma_bmff::fourcc_text(t.handler)),
            codec: info.and_then(|t| t.codec).map(ma_bmff::fourcc_text),
            language: info.and_then(|t| t.language.clone()),
            kind: info.map_or(StreamKindName::Data, crate::bmff::stream_kind),
            video: videos.contains(&id).then_some(id),
            encrypted: info.is_some_and(|t| t.encrypted),
            samples: stats.map_or(0, |x| x.samples),
            duration_s: crate::bmff::track_duration(info, stats.map_or(0, |x| x.ticks)),
        },
        t,
        Vec::new(),
        indexed,
    )
}

/// Arbre d'un MP4 (M8b, UI.MP4.TREE.01) : racine `bmff` ; film ⇒ `moov` › `track:<id>` (fMP4
/// local de même, sans nœud par fragment) ; variante fMP4 ⇒ `init:<k>` › `track:<id>` (placés
/// sous la variante par `ott::manifest_structure`) ; fragment seul ⇒ `track:<id>` de ses
/// `tfhd`. Une piste compte les messages qui la citent (`messages.track`) ; la pseudo-piste des
/// événements (`EMSG_TRACK`) n'a pas de nœud, ses messages comptent à la racine.
fn bmff_tree(
    media: &dyn MediaFile,
    b: &ma_open::BmffMedia,
    counts: &[NodeCounts],
    tracks: &[ma_store::TrackCounts],
    indexed: bool,
) -> Structure {
    let (s, generation) = b.structure();
    let kind = crate::bmff::kind_of(media);
    let videos: Vec<u32> = media.videos().iter().map(|v| v.id).collect();
    let track_node = |id: u32, info: Option<&ma_open::TrackInfo>| {
        mp4_track(&s, (&videos, tracks), id, info, indexed)
    };
    let movie_tracks = |m: &ma_open::MovieInfo| -> Vec<StructureNode> {
        m.tracks
            .iter()
            .filter(|t| t.track_id != ma_open::EMSG_TRACK)
            .map(|t| track_node(t.track_id, Some(t)))
            .collect()
    };
    let children = if let Some(table) = b.segment_table() {
        table
            .inits()
            .iter()
            .map(|init| {
                let sub = s.movie_in(&init.virt).map(movie_tracks).unwrap_or_default();
                node(
                    format!("init:{}", init.index),
                    NodeKind::InitSegment {
                        index: init.index,
                        uri: init.uri.clone(),
                    },
                    Tally::default(),
                    sub,
                    indexed,
                )
            })
            .collect()
    } else if kind == ma_open::BmffKind::Fragment && s.movies.is_empty() {
        s.lone_tracks
            .iter()
            .filter(|&&id| id != ma_open::EMSG_TRACK)
            .map(|&id| track_node(id, None))
            .collect()
    } else {
        s.movies
            .first()
            .map(|m| {
                #[expect(clippy::cast_precision_loss, reason = "durée affichée")]
                let duration_s = (m.timescale > 0 && m.duration > 0)
                    .then(|| m.duration as f64 / f64::from(m.timescale));
                let sub = movie_tracks(m);
                let duration_s = duration_s.or_else(|| {
                    sub.iter()
                        .filter_map(|n| match n.kind {
                            NodeKind::Track { duration_s, .. } => duration_s,
                            _ => None,
                        })
                        .reduce(f64::max)
                });
                node(
                    "moov".into(),
                    NodeKind::Movie {
                        timescale: m.timescale,
                        duration_s,
                    },
                    Tally::default(),
                    sub,
                    indexed,
                )
            })
            .into_iter()
            .collect()
    };
    let fragmented = matches!(
        kind,
        ma_open::BmffKind::Fragmented | ma_open::BmffKind::Fragment
    );
    let only = b.fragment_only();
    let root = node(
        "bmff".into(),
        NodeKind::Bmff {
            kind: crate::bmff::kind_name(kind),
            major_brand: s.brands.as_ref().map(|x| ma_bmff::fourcc_text(x.major)),
            compatible: s
                .brands
                .as_ref()
                .map(|x| {
                    x.compatible
                        .iter()
                        .map(|c| ma_bmff::fourcc_text(*c))
                        .collect()
                })
                .unwrap_or_default(),
            cmaf: s.brands.as_ref().is_some_and(ma_bmff::Brands::is_cmaf),
            fragments: fragmented.then(|| b.fragments().len()),
            init_missing: kind == ma_open::BmffKind::Fragment && s.movies.is_empty(),
            suggested_init: only
                .and_then(|f| f.suggested_init.as_ref())
                .map(|p| p.to_string_lossy().into_owned()),
        },
        Tally::sum(counts.iter()),
        children,
        indexed,
    );
    Structure { generation, root }
}

/// Assemble l'arbre (voir la documentation du module).
pub(crate) fn build(inputs: &Inputs) -> Structure {
    if let Some((s, generation)) = &inputs.ts {
        let programs: Vec<(u16, BTreeSet<u16>)> =
            s.programs.iter().map(|p| (p.number, members(p))).collect();
        let tree = TsTree {
            inputs,
            tr: inputs
                .tr
                .iter()
                .filter(|r| is_current(r, &programs))
                .collect(),
        };
        return Structure {
            generation: *generation,
            root: tree.root(s),
        };
    }
    let all = Tally::sum(inputs.counts.iter());
    let root = match convert::root(inputs.format) {
        RootInfo::RawEs { codec } => {
            // Le lecteur d'ES brut déclare sa piste unique, `ES_TRACK`, dès l'ouverture : la
            // liste n'est jamais vide pour un média ouvert. Le repli sur `ES_TRACK` (et non sur
            // une valeur inventée) garde l'identifiant de cette piste si un autre lecteur d'ES
            // n'en déclarait pas.
            let video = inputs.videos.first().map_or(ma_open::ES_TRACK, |v| v.id);
            node(
                format!("video:{video}"),
                NodeKind::RawEs { codec, video },
                all,
                Vec::new(),
                inputs.indexed,
            )
        }
        RootInfo::TransportStream { packet_size, .. } => node(
            "ts".into(),
            NodeKind::TransportStream {
                ts_id: None,
                packet_size,
            },
            all,
            Vec::new(),
            inputs.indexed,
        ),
        RootInfo::Other { name } => node(
            "file".into(),
            NodeKind::Other { name },
            all,
            Vec::new(),
            inputs.indexed,
        ),
        // Un MP4 a son arbre (`bmff_tree`) ; sans média lisible, une racine vide de sa forme.
        RootInfo::Bmff { kind } => node(
            "bmff".into(),
            NodeKind::Bmff {
                kind,
                major_brand: None,
                compatible: Vec::new(),
                cmaf: false,
                fragments: None,
                init_missing: false,
                suggested_init: None,
            },
            all,
            Vec::new(),
            inputs.indexed,
        ),
    };
    Structure {
        generation: 0,
        root,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_core::{Codec, Indicator};
    use ma_ts::PacketFormat;

    fn es(pid: u16, kind: StreamKind) -> EsInfo {
        EsInfo {
            pid,
            stream_type: 0x1B,
            kind,
            carries_pcr: false,
            analysed: matches!(kind, StreamKind::Video(Some(_))),
            id3: false,
            video: ma_core::descriptors::VideoDescriptors::default(),
            timing: ma_core::descriptors::TimingDescriptors::default(),
        }
    }

    fn mux() -> TsStructure {
        let prog = |number, pmt_pid, pids: [u16; 2]| Program {
            number,
            pmt_pid,
            pcr_pid: Some(pids[0]),
            service: None,
            streams: vec![
                es(pids[0], StreamKind::Video(Some(Codec::H264))),
                es(pids[1], StreamKind::Audio(Some(AudioKind::Aac))),
            ],
        };
        TsStructure {
            format: PacketFormat::Ts188,
            ts_id: Some(1),
            has_cat: false,
            programs: vec![
                prog(1, 0x1000, [0x100, 0x101]),
                prog(2, 0x1001, [0x200, 0x201]),
            ],
        }
    }

    fn inputs(counts: Vec<NodeCounts>, tr: Vec<TrStateRow>, indexed: bool) -> Inputs {
        Inputs {
            format: FormatKind::Ts {
                format: PacketFormat::Ts188,
                start: 0,
            },
            ts: Some((mux(), 3)),
            videos: Vec::new(),
            counts,
            tr,
            indexed,
        }
    }

    fn find<'a>(n: &'a StructureNode, id: &str) -> &'a StructureNode {
        fn walk<'a>(n: &'a StructureNode, id: &str) -> Option<&'a StructureNode> {
            if n.id == id {
                return Some(n);
            }
            n.children.iter().find_map(|c| walk(c, id))
        }
        walk(n, id).unwrap_or_else(|| panic!("nœud {id} absent"))
    }

    fn row(pid: Option<u16>, program: Option<u16>, state: IndicatorState) -> TrStateRow {
        TrStateRow {
            indicator: Indicator::ALL[0],
            pid,
            program,
            state,
            checks: 1,
            mean_bps: None,
        }
    }

    #[test]
    fn a_message_counted_by_pid_and_program_is_counted_once() {
        let c = NodeCounts {
            pid: Some(0x1000),
            program: Some(1),
            errors: 2,
            warnings: 0,
        };
        let tree = build(&inputs(vec![c], Vec::new(), true));
        let p = find(&tree.root, "prog:1");
        assert_eq!((p.errors, p.state), (2, NodeState::Error));
        assert_eq!(tree.root.errors, 2);
        assert_eq!(find(&tree.root, "prog:2").state, NodeState::Ok);
    }

    /// `analyzed`, `video` et `analysis` disent la même chose d'un flux vidéo : un codec connu
    /// dont la piste n'est pas (encore) dans l'index n'est ni analysé ni indexé (transport seul).
    #[test]
    fn video_flags_agree_with_the_index() {
        let stream = |tree: &Structure| match find(&tree.root, "pid:256").kind {
            NodeKind::Stream {
                analyzed,
                video,
                analysis,
                ..
            } => (analyzed, video, analysis),
            ref other => panic!("{other:?}"),
        };
        let mut i = inputs(Vec::new(), Vec::new(), true);
        assert_eq!(
            stream(&build(&i)),
            (false, None, StreamAnalysisName::Transport)
        );
        i.videos = vec![VideoTrack {
            id: 0x100,
            codec: Codec::H264,
            program: Some(1),
        }];
        assert_eq!(
            stream(&build(&i)),
            (true, Some(0x100), StreamAnalysisName::Indexed)
        );
        // L'AAC est découpé en trames, jamais « analysé » au sens d'une piste vidéo.
        match find(&build(&i).root, "pid:257").kind {
            NodeKind::Stream {
                analyzed, analysis, ..
            } => assert_eq!((analyzed, analysis), (false, StreamAnalysisName::Frames)),
            ref other => panic!("{other:?}"),
        }
    }

    #[test]
    fn indicator_states_light_nodes_without_counting() {
        let tree = build(&inputs(
            Vec::new(),
            vec![
                row(Some(0x201), Some(2), IndicatorState::Warning),
                row(Some(0x100), Some(2), IndicatorState::Error),
                row(None, Some(1), IndicatorState::Correct),
            ],
            false,
        ));
        let audio = find(&tree.root, "pid:513");
        assert_eq!((audio.state, audio.warnings), (NodeState::Warning, 0));
        assert_eq!(find(&tree.root, "prog:2").state, NodeState::Warning);
        // 0x100 n'est pas membre du programme 2 : clé périmée, ignorée partout.
        assert_eq!(find(&tree.root, "pid:256").state, NodeState::Pending);
        assert_eq!(find(&tree.root, "prog:1").state, NodeState::Pending);
        assert_eq!(tree.root.state, NodeState::Warning);
        assert_eq!(tree.generation, 3);
    }
}
