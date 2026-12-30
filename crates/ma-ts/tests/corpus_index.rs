//! Indexeur progressif sur le corpus généré : oracles `ffprobe`, préfixe publié stable, reprise,
//! horodatages, dégâts, troncature, annulation et mémoire.

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]

use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ma_core::{
    Codec, FrameEntry, Integrity, Leading, PictureType, RapKind, Samples, StampFlags, StampSource,
    VecSink,
};
use ma_io::testing::{LatencySource, MemSource, TruncatingSource};
use ma_io::{IoError, ReadAt};
use ma_store::ReadLane;
use ma_testkit::tstd_mux::{AUDIO_PID, PCR_PID, TestAu, TstdMux, VIDEO_PID};
use ma_testkit::{
    corpus_file, corpus_file_if_present, ffmpeg_es, ffprobe_frames, ffprobe_packets, manifest,
};
use ma_ts::{
    AuInfo, IndexError, IndexOptions, Loss, PacketFormat, StreamKind, TsIndex, index, probe,
    read_es, spawn_index,
};
use proptest::prelude::*;

const WRAP: i64 = 1 << 33;

/// Fichier du corpus en mémoire : octets, format, offset de la 1re synchronisation.
struct Loaded {
    data: Vec<u8>,
    format: PacketFormat,
    start: u64,
}

fn load(name: &str) -> Loaded {
    let path = corpus_file(name);
    let (_, format, start) = probe(&path).unwrap();
    Loaded {
        data: std::fs::read(&path).unwrap(),
        format,
        start,
    }
}

/// Résultat d'une indexation.
struct Run {
    index: Arc<TsIndex>,
    result: Result<(), IndexError>,
    sink: VecSink,
}

fn run_on(src: &dyn ReadAt, format: PacketFormat, start: u64, opts: &IndexOptions) -> Run {
    let index = Arc::new(TsIndex::for_test(format, src.len()));
    let mut sink = VecSink::default();
    let result = index_into(src, start, &index, opts, &mut sink);
    Run {
        index,
        result,
        sink,
    }
}

fn index_into(
    src: &dyn ReadAt,
    start: u64,
    out: &TsIndex,
    opts: &IndexOptions,
    sink: &mut VecSink,
) -> Result<(), IndexError> {
    index(src, start, out, opts, sink, &AtomicBool::new(false))
}

fn run_full(l: &Loaded) -> Run {
    let src = MemSource::new(l.data.clone());
    let opts = IndexOptions {
        syntax: ma_ts::SyntaxLevel::Full,
        ..IndexOptions::default()
    };
    let r = run_on(&src, l.format, l.start, &opts);
    r.result.as_ref().unwrap();
    r
}

/// PID de la 1re vidéo analysée, dans l'ordre des programmes puis de la PMT.
fn main_video(idx: &TsIndex) -> u16 {
    idx.structure()
        .programs
        .iter()
        .flat_map(|p| &p.streams)
        .find(|s| s.analysed && matches!(s.kind, StreamKind::Video(Some(_))))
        .map(|s| s.pid)
        .expect("aucune vidéo analysée")
}

type Entries = Vec<(FrameEntry, AuInfo)>;

/// Entrées publiées d'une vidéo, en ordre de décodage.
fn entries(idx: &TsIndex, pid: u16) -> Entries {
    let n = idx
        .with_video(pid, ma_ts::VideoIndex::published)
        .unwrap_or(0);
    (0..n)
        .map(|d| {
            let e = idx.with_video(pid, |v| v.entry(d)).flatten().unwrap();
            (e, idx.au(pid, d).unwrap().unwrap())
        })
        .collect()
}

/// PTS du flux (`pts_raw`, comparables à ceux de `ffprobe`) en ordre de présentation (vérifie
/// au passage que `pres_idx` est une permutation et que `decode_idx_of` en est l'inverse).
fn pres_pts(idx: &TsIndex, pid: u16) -> Vec<i64> {
    let e = entries(idx, pid);
    let mut by_pres = vec![None; e.len()];
    for (f, a) in &e {
        assert!(by_pres[f.pres_idx as usize].is_none(), "pres_idx en double");
        by_pres[f.pres_idx as usize] = Some(a.pts_raw);
        let back = idx
            .with_video(pid, |v| v.decode_idx_of(f.pres_idx))
            .flatten();
        assert_eq!(back, Some(f.decode_idx));
    }
    by_pres.into_iter().map(Option::unwrap).collect()
}

/// Valeur de la clé `key` (ligne `key = "…"`) d'un bloc `[[file]]` du manifeste.
fn manifest_value<'a>(block: &'a str, key: &str) -> Option<&'a str> {
    block.lines().find_map(|l| {
        l.trim()
            .strip_prefix(key)?
            .trim_start()
            .strip_prefix("= \"")?
            .strip_suffix('"')
    })
}

/// Noms du manifeste (lignes `name = "…"`) des fichiers TS : conteneur déclaré par l'extension
/// du fichier (`file = "….ts"`) ; les ES bruts, MP4/MOV/fMP4 (M8b) et sources HLS n'en sont
/// pas.
fn corpus_names() -> Vec<String> {
    let text = include_str!("../../../corpus/manifest.toml");
    text.split("[[file]]")
        .skip(1)
        .filter(|block| {
            manifest_value(block, "file").is_some_and(|f| {
                std::path::Path::new(f)
                    .extension()
                    .is_some_and(|x| x == "ts")
            })
        })
        // Les fichiers à défauts injectés (`tr_injected`, M3) sont jugés par l'oracle TR 101 290
        // (attendus du manifeste), pas par ces contrôles d'indexation sur un TS sain.
        .filter(|block| !block.contains("\"tr_injected\""))
        // Les fichiers fautifs par construction (`syntax_error`, M4) ont leurs messages attendus
        // au manifeste (`ma-open`, `corrupted_corpus_messages_equal_the_manifest`).
        .filter(|block| !block.contains("\"syntax_error\""))
        // Les sources HLS (feature `hls`, M8a) sont des dossiers de segments servis par HTTP :
        // leurs segments sont indexés par le moteur OTT (`ma-engine`, e2e `hls.spec.ts`).
        .filter(|block| !block.contains("\"hls\""))
        .filter_map(|block| manifest_value(block, "name").map(str::to_owned))
        .collect()
}

/// Les PTS de `ffprobe` sont ceux de l'index à un multiple de 2^33 près, le même pour tous
/// (`FFmpeg` ramène un flux qui boucle autour de 0, l'index déroule vers le haut).
fn same_modulo_wrap(ours: &[i64], theirs: &[i64]) -> bool {
    let Some(k) = ours.first().zip(theirs.first()).map(|(a, b)| a - b) else {
        return ours.len() == theirs.len();
    };
    k % WRAP == 0 && ours.len() == theirs.len() && ours.iter().zip(theirs).all(|(a, b)| a - b == k)
}

#[test]
fn index_matches_ffprobe() {
    let names: Vec<String> = corpus_names()
        .into_iter()
        .filter(|n| !manifest(n).big)
        .collect();
    assert!(names.len() >= 20, "{names:?}");
    for name in &names {
        let e = manifest(name);
        let run = run_full(&load(name));
        let pid = main_video(&run.index);
        let n = run
            .index
            .with_video(pid, ma_ts::VideoIndex::published)
            .unwrap();
        // `ffprobe` ne lit pas les paquets de 208 octets, et prend le flux VC-1 sans données de
        // `ts_unsupported` pour 1re vidéo : l'oracle est alors le fichier source, dont la vidéo
        // est identique (seuls l'emballage des paquets ou la PMT diffèrent).
        let oracle = if e.has("packet_208") || e.has("extra_streams") {
            corpus_file(e.derived_from.as_deref().unwrap())
        } else {
            corpus_file(name)
        };
        let pts = pres_pts(&run.index, pid);
        if e.has("pes_grouped") {
            // Une AU sur deux n'a pas de PTS : `ffprobe_frames` refuse ces images. Les PTS
            // présents (paquets `ffprobe`) sont ceux des AU non estimées, dans l'ordre.
            let packets = ffprobe_packets(&oracle);
            assert_eq!(n as usize, packets.len(), "{name}");
            let real: Vec<i64> = entries(&run.index, pid)
                .iter()
                .filter(|(_, a)| !a.pts_estimated)
                .map(|(_, a)| a.pts_raw)
                .collect();
            let theirs: Vec<i64> = packets.iter().filter_map(|p| p.pts).collect();
            assert!(same_modulo_wrap(&real, &theirs), "{name}");
        } else if e.has("starts_mid_gop") || e.has("starts_at_cra") {
            // R1 : le fichier ne commence pas sur un RAP propre. L'index garde toutes les AU
            // (autant que de paquets `ffprobe`) ; `FFmpeg` ne sort pas les images non
            // décodables de tête, donc ses PTS sont un sous-ensemble de ceux de l'index.
            let packets = ffprobe_packets(&oracle);
            assert_eq!(n as usize, packets.len(), "{name}");
            let frames = ffprobe_frames(&oracle);
            assert!(!frames.is_empty() && frames.len() <= n as usize, "{name}");
            let ours: BTreeSet<i64> = pts.iter().copied().collect();
            // Multiple de 2^33 le plus proche de l'écart entre les deux premiers PTS.
            let d = ours.iter().next().unwrap() - frames[0].pts;
            let k = (d + WRAP / 2).div_euclid(WRAP) * WRAP;
            assert!(
                frames.iter().all(|f| ours.contains(&(f.pts + k))),
                "{name} : PTS de ffprobe absents de l'index"
            );
        } else {
            assert_eq!(n, e.frames, "{name}");
            let theirs: Vec<i64> = ffprobe_frames(&oracle).iter().map(|f| f.pts).collect();
            assert!(
                same_modulo_wrap(&pts, &theirs),
                "{name} : PTS en ordre de présentation différents de ffprobe\n{:?}\n{:?}",
                (pts.len(), theirs.len()),
                pts.iter()
                    .zip(&theirs)
                    .enumerate()
                    .find(|(_, (a, b))| a != b)
            );
        }
        assert!(run.index.progress().complete, "{name}");
    }
}

/// Source qui relève l'index publié à chaque lecture (l'indexeur ne tient aucun verrou pendant
/// une lecture).
struct Snapshotting {
    inner: MemSource,
    index: Arc<TsIndex>,
    snaps: Mutex<Vec<Entries>>,
}

impl ReadAt for Snapshotting {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        if let Some(&(pid, _)) = self.index.videos().first() {
            let snap = entries(&self.index, pid);
            self.snaps.lock().unwrap().push(snap);
        }
        self.inner.read_at(offset, buf)
    }
}

/// Indexe `l` par blocs de `chunk_size`, publication à chaque bloc ; rend les relevés.
fn snapshots(l: &Loaded, chunk_size: usize) -> (Vec<Entries>, Run) {
    let index = Arc::new(TsIndex::for_test(l.format, l.data.len() as u64));
    let src = Snapshotting {
        inner: MemSource::new(l.data.clone()),
        index: index.clone(),
        snaps: Mutex::new(Vec::new()),
    };
    let opts = IndexOptions {
        chunk_size,
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let mut sink = VecSink::default();
    let result = index_into(&src, l.start, &index, &opts, &mut sink);
    let snaps = src.snaps.into_inner().unwrap();
    (
        snaps,
        Run {
            index,
            result,
            sink,
        },
    )
}

const STABLE_FILES: [&str; 3] = [
    "h264_720p_closed",
    "hevc_720p_open_gop",
    "h264_720p_recovery",
];

/// Fichier et index complet de référence, calculés une fois.
fn reference(i: usize) -> &'static (Loaded, Entries) {
    static REFS: OnceLock<Vec<(Loaded, Entries)>> = OnceLock::new();
    &REFS.get_or_init(|| {
        STABLE_FILES
            .iter()
            .map(|n| {
                let l = load(n);
                let run = run_full(&l);
                let e = entries(&run.index, main_video(&run.index));
                (l, e)
            })
            .collect()
    })[i]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]

    /// La taille de bloc parcourt toute la plage du lecteur (16 Kio à 4 Mio, `scan.rs`), sans
    /// multiple de 188 imposé ; les petits blocs (16 à 64 Kio, beaucoup de publications) restent
    /// tirés une fois sur deux. Un instantané partiel n'est exigé que si le fichier compte au
    /// moins deux blocs.
    #[test]
    fn published_entries_never_change(
        block in prop_oneof![(16usize << 10)..(64 << 10), (16usize << 10)..=(4 << 20)],
        file in 0usize..STABLE_FILES.len(),
    ) {
        let (l, full) = reference(file);
        let (snaps, run) = snapshots(l, block);
        run.result.unwrap();
        let fin = entries(&run.index, main_video(&run.index));
        prop_assert_eq!(&fin, full);
        let partial = snaps.iter().filter(|s| !s.is_empty() && s.len() < full.len()).count();
        if 2 * block <= l.data.len() {
            prop_assert!(partial > 0, "aucun instantané partiel");
        }
        for s in &snaps {
            prop_assert!(s.len() <= full.len());
            prop_assert_eq!(&s[..], &full[..s.len()]);
        }
    }
}

#[test]
fn partial_index_ends_on_a_rap() {
    for (i, name) in STABLE_FILES.iter().enumerate() {
        let (l, full) = reference(i);
        let (snaps, run) = snapshots(l, 1 << 16);
        run.result.unwrap();
        let mut partial = 0;
        for s in snaps
            .iter()
            .filter(|s| !s.is_empty() && s.len() < full.len())
        {
            partial += 1;
            assert_ne!(full[s.len()].0.rap, RapKind::None, "{name}");
        }
        assert!(partial > 0, "{name}");
    }
}

/// Indexe `l` coupé à `cut` octets (`TruncatingSource`).
fn run_truncated(l: &Loaded, cut: u64) -> Run {
    let src = TruncatingSource::new(MemSource::new(l.data.clone()), cut);
    run_on(&src, l.format, l.start, &IndexOptions::default())
}

#[test]
fn open_gop_cra_waits_for_next_rap() {
    let l = load("hevc_720p_open_gop");
    let full = run_full(&l);
    let pid = main_video(&full.index);
    let e = entries(&full.index, pid);
    let raps: Vec<usize> = (0..e.len())
        .filter(|&d| e[d].0.rap != RapKind::None)
        .collect();
    assert!(raps.len() >= 4, "{raps:?}");
    assert!(raps[1..].iter().all(|&d| e[d].0.rap == RapKind::Cra));
    // La CRA n° 2 est vue (l'AU qui la suit aussi), pas la n° 3 : le préfixe publié s'arrête à
    // la CRA n° 1 ; la CRA n° 2 et ses RASL attendent le RAP suivant.
    for w in 1..3 {
        let (cra, next) = (raps[w + 1], raps[w + 2]);
        let cut = e[cra + 2].1.start.packet_offset;
        assert!(cut < e[next].1.start.packet_offset);
        let run = run_truncated(&l, cut);
        assert!(matches!(
            run.result,
            Err(IndexError::Io(IoError::Truncated { .. }))
        ));
        let got = entries(&run.index, pid);
        assert_eq!(got.len(), raps[w], "coupure après la CRA {cra}");
        assert_eq!(got[..], e[..got.len()]);
        assert!(!run.index.progress().complete);
    }
}

/// Métadonnées `ma-es` des AU de l'ES extrait par `ffmpeg` (ordre de décodage).
fn es_metas(path: &std::path::Path, codec: Codec) -> Vec<ma_es::AuMeta> {
    let es = ffmpeg_es(path);
    let mut f = ma_es::framer(codec);
    let mut out = Vec::new();
    f.push(&es, &mut out);
    f.finish(&mut out);
    out.iter().map(|b| b.meta).collect()
}

#[ma_trace::covers("NAV.ORACLE.03")]
#[test]
fn recovery_span_from_reference_count() {
    let name = "h264_720p_recovery";
    let run = run_full(&load(name));
    let pid = main_video(&run.index);
    let e = entries(&run.index, pid);
    let metas = es_metas(&corpus_file(name), Codec::H264);
    assert_eq!(metas.len(), e.len());
    let gop = manifest(name).gop;
    let mut seen = 0;
    for (j, m) in metas.iter().enumerate() {
        let ma_es::RapClass::Recovery { frame_cnt, .. } = m.rap else {
            continue;
        };
        // R : 1re AU à partir du RAP telle que [RAP, R) compte `frame_cnt` AU de référence.
        let mut refs = 0;
        let r = (j..metas.len())
            .find(|&i| {
                if refs == frame_cnt {
                    return true;
                }
                refs += u32::from(metas[i].reference);
                false
            })
            .expect("point de reprise non résolu");
        let span = e[r].0.pres_idx.saturating_sub(e[j].0.pres_idx);
        assert_eq!(
            e[j].0.rap,
            RapKind::Recovery {
                pres_span: span,
                broken_link: false,
                exact: true
            },
            "AU {j}"
        );
        assert!(span <= gop);
        seen += 1;
    }
    assert!(seen >= 5, "{seen}");
    // Les B qui précèdent un point de reprise (GOP ouvert) dépendent du GOP précédent.
    assert!(e.iter().any(|(f, _)| f.leading == Leading::Skippable));
}

/// Rafraîchissement progressif (x264 `intra-refresh`) : une seule IDR, puis des P portant le SEI
/// recovery point (M8-0, Tâche 3) ; chaque fenêtre de reprise dure `recovery_frame_cnt` = 24 images.
#[ma_trace::covers("NAV.ORACLE.03")]
#[test]
fn intra_refresh_recovery_spans() {
    let name = "h264_360p_intra_refresh";
    let run = run_full(&load(name));
    let pid = main_video(&run.index);
    let e = entries(&run.index, pid);
    assert_eq!(e[0].0.rap, RapKind::Idr);
    for d in [25, 50, 75] {
        assert_eq!(e[d].0.picture, PictureType::P, "AU {d}");
        assert_eq!(
            e[d].0.rap,
            RapKind::Recovery {
                pres_span: 24,
                broken_link: false,
                exact: true
            },
            "AU {d}"
        );
    }
    let raps: Vec<usize> = (0..e.len())
        .filter(|&d| e[d].0.rap != RapKind::None)
        .collect();
    assert_eq!(raps, [0, 25, 50, 75]);
}

#[test]
fn pts_wrap_keeps_presentation_order() {
    let run = run_full(&load("h264_720p_pts_wrap"));
    let pid = main_video(&run.index);
    let pts = pres_pts(&run.index, pid);
    assert_eq!(pts.len(), 250);
    assert!(pts.windows(2).all(|w| w[0] < w[1]), "PTS non croissants");
    assert!(pts[0] < WRAP && *pts.last().unwrap() > WRAP, "{pts:?}");
}

/// PCR déroulés, écrits en base puis relus (M2a : `pcr_samples_are_unwrapped`).
#[test]
fn pcrs_are_read_back_from_the_store() {
    let run = run_full(&load("h264_720p_pts_wrap"));
    let s = run.index.structure();
    let pcr_pid = s.programs[0].pcr_pid.unwrap();
    let pcrs = run.index.store().pcrs(pcr_pid, 0, u64::MAX).unwrap();
    assert!(pcrs.iter().all(|p| p.pid == pcr_pid));
    // Par fenêtres d'offsets : la même suite.
    let half = pcrs[pcrs.len() / 2].offset;
    let mut windows = run.index.store().pcrs(pcr_pid, 0, half - 1).unwrap();
    windows.extend(run.index.store().pcrs(pcr_pid, half, u64::MAX).unwrap());
    assert_eq!(windows, pcrs);
    assert!(pcrs.len() > 50, "{}", pcrs.len());
    assert!(pcrs.windows(2).all(|w| w[0].pcr < w[1].pcr
        && w[0].offset < w[1].offset
        && w[0].packet_index < w[1].packet_index));
    assert!(pcrs[0].pcr < WRAP * 300 && pcrs.last().unwrap().pcr > WRAP * 300);
    assert!(pcrs.iter().all(|p| !p.discontinuity));
}

#[test]
fn au_without_pts_gets_estimated_pts() {
    let run = run_full(&load("h264_720p_pes_grouped"));
    let pid = main_video(&run.index);
    let e = entries(&run.index, pid);
    assert_eq!(e.len(), 100);
    let unique: BTreeSet<i64> = e.iter().map(|(f, _)| f.pts).collect();
    assert_eq!(unique.len(), 100);
    assert_eq!(e.iter().filter(|(_, a)| a.pts_estimated).count(), 50);
    assert!(e.iter().all(|(f, _)| f.pres_idx == f.decode_idx));
    let msgs: Vec<_> = run
        .sink
        .messages
        .iter()
        .filter(|m| m.id == "ts-au-no-pts")
        .collect();
    assert_eq!(msgs.len(), 50);
    assert!(
        msgs.iter()
            .all(|m| m.pid == Some(pid)
                && m.decode_idx.is_some_and(|d| e[d as usize].1.pts_estimated))
    );
}

/// Offsets des paquets du PID `pid` dans `data`.
fn packets_of(l: &Loaded, pid: u16) -> Vec<u64> {
    let size = l.format.size() as u64;
    let count = (l.data.len() as u64 - l.start) / size;
    (0..count)
        .map(|i| l.start + i * size)
        .filter(|&o| {
            let p = &l.data[o as usize..];
            u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]) == pid
        })
        .collect()
}

/// Retire le paquet `lost` (188 octets) de `l`, réindexe et vérifie qu'une seule rupture de
/// continuité est signalée ; rend l'index sans perte et l'index avec perte.
fn index_without_packet(l: &Loaded, lost: u64) -> (Entries, Entries) {
    let full = run_full(l);
    let pid = main_video(&full.index);
    let mut data = l.data.clone();
    data.drain(lost as usize..lost as usize + 188);
    let cut = Loaded {
        data,
        format: l.format,
        start: l.start,
    };
    let run = run_full(&cut);
    let gaps = run
        .sink
        .messages
        .iter()
        .filter(|m| m.id == "ts-cc-gap")
        .count();
    assert_eq!(gaps, 1);
    (entries(&full.index, pid), entries(&run.index, pid))
}

/// Seule l'AU `hit` est `damaged` ; toutes les autres entrées sont identiques à l'index sans
/// perte (`FrameEntry`, taille, PTS, `damaged`). Les positions, elles, glissent d'un paquet.
fn only_damaged(e: &Entries, got: &Entries, hit: usize) {
    assert_eq!(got.len(), e.len(), "published() a changé");
    let damaged: Vec<usize> = (0..got.len()).filter(|&d| got[d].1.damaged).collect();
    assert_eq!(damaged, [hit]);
    for d in 0..e.len() {
        assert_eq!(got[d].0, e[d].0, "FrameEntry {d}");
        assert_eq!(got[d].1.pts, e[d].1.pts, "PTS {d}");
        if d != hit {
            assert_eq!(
                (got[d].1.size, got[d].1.damaged),
                (e[d].1.size, e[d].1.damaged),
                "AU {d}"
            );
        }
    }
}

/// Paquet perdu au milieu de l'AU 100 (R12) : le découpeur n'est pas réinitialisé, l'AU reste
/// dans l'index, `damaged`, avec 184 octets de moins.
///
/// Compromis de R12 (non exercés ici, voir la doc du module) : un code de début perdu dans le
/// trou fusionne deux AU (une entrée `damaged`, `published()` − 1) ; un faux `00 00 01` peut
/// naître des octets recollés de part et d'autre du trou.
#[test]
fn lost_packet_damages_only_its_au() {
    let l = load("h264_720p_closed");
    let full = run_full(&l);
    let pid = main_video(&full.index);
    let e = entries(&full.index, pid);
    let target = &e[100].1;
    // Paquet de données plein (sans champ d'adaptation) strictement à l'intérieur de l'AU.
    let inside: Vec<u64> = packets_of(&l, pid)
        .into_iter()
        .filter(|&o| o > target.start.packet_offset && o < target.end.packet_offset)
        .filter(|&o| l.data[o as usize + 3] & 0x30 == 0x10)
        .collect();
    assert!(inside.len() > 4);
    let (e, got) = index_without_packet(&l, inside[inside.len() / 2]);
    only_damaged(&e, &got, 100);
    assert_eq!(got[100].1.size, e[100].1.size - 184);
}

/// Perte du dernier paquet du PES de l'AU 100 : le trou est à la fin de l'AU (`g == end`),
/// qui est marquée ; l'AU 101, qui commence juste après le trou, est intacte.
#[test]
fn lost_last_packet_of_pes_damages_its_au() {
    let l = load("h264_720p_closed");
    let full = run_full(&l);
    let pid = main_video(&full.index);
    let e = entries(&full.index, pid);
    let next = e[101].1.start.packet_offset;
    let last = packets_of(&l, pid)
        .into_iter()
        .filter(|&o| o > e[100].1.start.packet_offset && o < next)
        .max()
        .unwrap();
    let (e, got) = index_without_packet(&l, last);
    only_damaged(&e, &got, 100);
    assert!(got[100].1.size < e[100].1.size);
}

#[test]
fn truncated_during_indexing_keeps_partial_index() {
    let l = load("h264_720p_closed");
    let full = run_full(&l);
    let pid = main_video(&full.index);
    let e = entries(&full.index, pid);
    let run = run_truncated(&l, l.data.len() as u64 / 2);
    assert!(
        matches!(run.result, Err(IndexError::Io(IoError::Truncated { .. }))),
        "{:?}",
        run.result
    );
    let got = entries(&run.index, pid);
    assert!(!got.is_empty() && got.len() < e.len(), "{}", got.len());
    assert_eq!(got[..], e[..got.len()]);
    let p = run.index.progress();
    assert!(!p.complete && p.bytes_done > 0 && p.bytes_done <= p.bytes_total);
}

#[ma_trace::covers("PERF.JOB.01")]
#[test]
fn cancel_stops_within_500ms() {
    let l = load("hevc_720p_main10");
    let src: Arc<dyn ReadAt> = Arc::new(LatencySource::new(
        MemSource::new(l.data.clone()),
        Duration::from_millis(5),
    ));
    let out = Arc::new(TsIndex::for_test(l.format, l.data.len() as u64));
    let opts = IndexOptions {
        chunk_size: 64 << 10,
        ..IndexOptions::default()
    };
    let handle = spawn_index(
        src,
        l.start,
        out.clone(),
        opts,
        Box::new(VecSink::default()),
    );
    std::thread::sleep(Duration::from_millis(100));
    let t0 = Instant::now();
    handle.cancel();
    let r = handle.join();
    let took = t0.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
    assert!(matches!(r, Err(IndexError::Cancelled)), "{r:?}");
    assert!(!out.progress().complete);
    let pid = main_video(&out);
    let n = out.with_video(pid, ma_ts::VideoIndex::published).unwrap();
    let e = entries(&out, pid);
    assert_eq!(e.len(), n as usize);
}

#[test]
fn spawned_index_completes_and_drop_cancels() {
    let l = load("h264_720p_nob");
    let src: Arc<dyn ReadAt> = Arc::new(MemSource::new(l.data.clone()));
    let out = Arc::new(TsIndex::for_test(l.format, l.data.len() as u64));
    let h = spawn_index(
        src.clone(),
        l.start,
        out.clone(),
        IndexOptions::default(),
        Box::new(VecSink::default()),
    );
    h.join().unwrap();
    assert!(out.progress().complete);
    assert_eq!(out.progress().bytes_done, out.progress().bytes_total);
    assert_eq!(entries(&out, main_video(&out)).len(), 100);
    // Abandon du handle : annulation puis attente, sans blocage.
    let slow: Arc<dyn ReadAt> = Arc::new(LatencySource::new(
        MemSource::new(l.data.clone()),
        Duration::from_millis(20),
    ));
    let out = Arc::new(TsIndex::for_test(l.format, l.data.len() as u64));
    let opts = IndexOptions {
        chunk_size: 16 << 10,
        ..IndexOptions::default()
    };
    let t0 = Instant::now();
    drop(spawn_index(
        slow,
        l.start,
        out.clone(),
        opts,
        Box::new(VecSink::default()),
    ));
    assert!(t0.elapsed() < Duration::from_millis(500));
    assert!(!out.progress().complete);
}

/// Nom du test de mémoire à exécuter dans ce processus (processus enfant de [`in_own_process`]).
const MEMORY_CHILD: &str = "MA_TS_MEMORY_CHILD";
/// Fichier que l'enfant crée une fois sa mesure finie (preuve qu'il a bien exécuté le test).
const MEMORY_DONE: &str = "MA_TS_MEMORY_DONE";

/// Mesure de mémoire dans un processus à elle (Tâche 17c). `VmHWM` vaut pour tout le processus :
/// sous `cargo test`, qui exécute les tests en fils d'un même processus, la mémoire des tests
/// voisins s'ajoutait à la mesure (`mpts_long` : +90 Mio relevés avec 4 fils, pour moins de 64
/// attendus). Le test se relance seul dans un processus enfant (`--exact`), qui fait la mesure et
/// ses vérifications ; le parent attend sa fin (au plus `limit`, enfant tué au-delà) et échoue si
/// l'enfant échoue ou n'a pas exécuté le test. Rend vrai dans l'enfant, faux dans le parent.
fn in_own_process(name: &str, limit: Duration) -> bool {
    if std::env::var(MEMORY_CHILD).is_ok_and(|n| n == name) {
        return true;
    }
    let dir = tempfile::tempdir().unwrap();
    let done = dir.path().join("fait");
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture", "--test-threads", "1"])
        .env(MEMORY_CHILD, name)
        .env(MEMORY_DONE, &done)
        .spawn()
        .expect("processus enfant");
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{name} : processus enfant arrêté après {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(
        status.success(),
        "{name} : processus enfant en échec ({status})"
    );
    assert!(
        done.exists(),
        "{name} : test non exécuté dans le processus enfant"
    );
    false
}

/// Fin de la mesure dans l'enfant (voir [`in_own_process`]).
fn measured() {
    if let Some(done) = std::env::var_os(MEMORY_DONE) {
        std::fs::write(done, b"").unwrap();
    }
}

/// `VmHWM` du processus, en octets.
fn vm_hwm() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    let kib: u64 = line
        .split_whitespace()
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap();
    kib * 1024
}

#[ma_trace::covers("PERF.INDEX.02")]
#[test]
fn indexing_uhd_big_memory_under_200_mib() {
    let Some(path) = corpus_file_if_present("uhd_big") else {
        eprintln!("uhd_big absent : test non exécuté (cargo xtask corpus gen --big)");
        return;
    };
    if !in_own_process(
        "indexing_uhd_big_memory_under_200_mib",
        Duration::from_secs(600),
    ) {
        return;
    }
    let before = vm_hwm();
    let (src, format, start) = probe(&path).unwrap();
    let out = TsIndex::for_test(format, src.len());
    let t0 = Instant::now();
    index_into(
        &src,
        start,
        &out,
        &IndexOptions::default(),
        &mut VecSink::default(),
    )
    .unwrap();
    let after = vm_hwm();
    let pid = main_video(&out);
    let n = out.with_video(pid, ma_ts::VideoIndex::published).unwrap();
    eprintln!(
        "uhd_big : {n} images, VmHWM {} → {} Mio (+{} Mio), {:?}",
        before >> 20,
        after >> 20,
        (after - before) >> 20,
        t0.elapsed()
    );
    assert!(n >= 1000 && n.is_multiple_of(1000), "{n}");
    assert!(after - before < 200 << 20);
    measured();
}

#[test]
fn multiple_videos_indexed() {
    let run = run_full(&load("mpts_3prog"));
    let videos = run.index.videos();
    assert_eq!(videos.len(), 3, "{videos:?}");
    let s = run.index.structure();
    let pids: Vec<u16> = s
        .programs
        .iter()
        .flat_map(|p| &p.streams)
        .filter(|s| s.analysed)
        .map(|s| s.pid)
        .collect();
    assert_eq!(videos.iter().map(|v| v.0).collect::<Vec<_>>(), pids);
    for (pid, codec) in videos {
        assert_eq!(codec, Codec::H264);
        assert_eq!(entries(&run.index, pid).len(), 50, "PID {pid:#x}");
    }
}

/// Les plages `[start, end)` de l'index relisent exactement l'ES extrait par `ffmpeg`, AU par
/// AU, quel que soit le découpage en PES (PES coupés en deux, groupés, paquets 204 et TTS).
#[test]
fn au_ranges_reread_the_es() {
    for name in [
        "h264_720p_pes_split",
        "h264_720p_pes_grouped",
        "ts204_h264",
        "tts_h264",
        "mpeg2_576i_closed",
    ] {
        let path = corpus_file(name);
        let (src, format, start) = probe(&path).unwrap();
        let out = TsIndex::for_test(format, src.len());
        index_into(
            &src,
            start,
            &out,
            &IndexOptions::default(),
            &mut VecSink::default(),
        )
        .unwrap();
        let pid = main_video(&out);
        let mut es = Vec::new();
        let mut buf = Vec::new();
        for (_, a) in entries(&out, pid) {
            read_es(&src, format, pid, a.start, a.end, &mut buf).unwrap();
            assert_eq!(buf.len(), a.size as usize, "{name}");
            es.extend_from_slice(&buf);
        }
        assert!(es == ffmpeg_es(&path), "{name} : ES relu différent");
    }
}

/// Indexe `src` avec une publication périodique très rare (1 h) : seuls les plafonds d'attente
/// déclenchent une publication avant la fin. Vérifie qu'aucune coupe n'est forcée ni aucune
/// discontinuité vue, et rend les entrées de chaque vidéo.
fn rare_publication(
    src: &dyn ReadAt,
    format: PacketFormat,
    start: u64,
    name: &str,
) -> Vec<Entries> {
    let opts = IndexOptions {
        publish_every: Duration::from_secs(3600),
        ..IndexOptions::default()
    };
    let run = run_on(src, format, start, &opts);
    run.result.as_ref().unwrap();
    for id in ["ts-index-forced-publish", "ts-pts-discontinuity"] {
        let n = run.sink.messages.iter().filter(|m| m.id == id).count();
        assert_eq!(n, 0, "{name} : {n} × {id}");
    }
    run.index
        .videos()
        .iter()
        .map(|&(pid, _)| entries(&run.index, pid))
        .collect()
}

fn default_publication(src: &dyn ReadAt, format: PacketFormat, start: u64) -> Vec<Entries> {
    let run = run_on(src, format, start, &IndexOptions::default());
    run.result.as_ref().unwrap();
    run.index
        .videos()
        .iter()
        .map(|&(pid, _)| entries(&run.index, pid))
        .collect()
}

/// Flux sains : la coupe normale (`cut`) est tentée avant toute publication forcée, même quand
/// la publication périodique n'a jamais lieu ; l'index est celui de la publication par défaut.
#[test]
fn rare_publication_never_forces_on_sane_corpus() {
    // `ts_two_videos` porte, par construction, un recul de PTS (M8-0, Tâche 4) : la discontinuité
    // est attendue, jugée par les tests d'alignement.
    for name in corpus_names()
        .iter()
        .filter(|n| !manifest(n).big && !manifest(n).has("two_videos"))
    {
        let l = load(name);
        let src = MemSource::new(l.data.clone());
        let rare = rare_publication(&src, l.format, l.start, name);
        assert!(
            rare == default_publication(&src, l.format, l.start),
            "{name}"
        );
    }
}

#[test]
fn rare_publication_never_forces_on_uhd_big() {
    let Some(path) = corpus_file_if_present("uhd_big") else {
        eprintln!("uhd_big absent : test non exécuté (cargo xtask corpus gen --big)");
        return;
    };
    let (src, format, start) = probe(&path).unwrap();
    let rare = rare_publication(&src, format, start, "uhd_big");
    assert!(rare[0].len() >= 62_000);
    assert!(rare == default_publication(&src, format, start), "uhd_big");
}

/// Spec M2b §10.1 : table compacte en mémoire, au plus 16 octets par image (le détail est en
/// base, la traîne libérée après le `flush` final).
#[test]
fn video_index_heap_is_compact() {
    let Some(path) = corpus_file_if_present("uhd_big") else {
        eprintln!("uhd_big absent : test non exécuté (cargo xtask corpus gen --big)");
        return;
    };
    let (src, format, start) = probe(&path).unwrap();
    let out = TsIndex::for_test(format, src.len());
    index_into(
        &src,
        start,
        &out,
        &IndexOptions::default(),
        &mut VecSink::default(),
    )
    .unwrap();
    let pid = main_video(&out);
    let (heap, pending, n) = out
        .with_video(pid, |v| (v.heap_bytes(), v.pending_bytes(), v.published()))
        .unwrap();
    eprintln!(
        "uhd_big : {n} images, {heap} octets ({} o/image)",
        heap / n as usize
    );
    assert!(n > 0 && heap / n as usize <= 16, "{heap} / {n}");
    assert_eq!(pending, 0);
}

/// Après le `flush` final, chaque piste vidéo est validée en entier : aucun trou (sinon la
/// traîne ne serait jamais libérée), aucune traîne en mémoire.
#[test]
fn final_flush_leaves_no_gap_and_no_tail() {
    for name in ["mpts_3prog", "h264_720p_closed", "hevc_720p_open_gop"] {
        let run = run_full(&load(name));
        let store = run.index.store();
        for (pid, _) in run.index.videos() {
            let (n, pending) = run
                .index
                .with_video(pid, |v| (v.published(), v.pending_bytes()))
                .unwrap();
            assert!(n > 0, "{name} {pid:#x}");
            assert_eq!(store.frame_gaps(u32::from(pid)), 0, "{name} {pid:#x}");
            assert_eq!(store.committed_frames(u32::from(pid)), n, "{name} {pid:#x}");
            assert_eq!(pending, 0, "{name} {pid:#x}");
        }
    }
}

/// Mémoire bornée sur un MPTS long (`mpts_long`, 1 h, 6 programmes) : table compacte d'au plus
/// 16 octets par image pour chaque vidéo, aucune traîne ni aucun trou après la fin (six pistes
/// dont les lots se croisent dans la file d'écriture), et une mémoire du processus qui ne garde
/// ni le détail ni les PCR (M2a : ~80 Mio pour 1 h de ce MPTS).
#[test]
fn mpts_long_memory_is_bounded() {
    let Some(path) = corpus_file_if_present("mpts_long") else {
        eprintln!("mpts_long absent : test non exécuté (cargo xtask corpus gen --big)");
        return;
    };
    if !in_own_process("mpts_long_memory_is_bounded", Duration::from_secs(600)) {
        return;
    }
    let before = vm_hwm();
    let (src, format, start) = probe(&path).unwrap();
    let out = TsIndex::for_test(format, src.len());
    index_into(
        &src,
        start,
        &out,
        &IndexOptions::default(),
        &mut VecSink::default(),
    )
    .unwrap();
    let after = vm_hwm();
    let videos = out.videos();
    assert_eq!(videos.len(), 6, "{videos:?}");
    for (pid, _) in videos {
        let (n, heap, pending) = out
            .with_video(pid, |v| (v.published(), v.heap_bytes(), v.pending_bytes()))
            .unwrap();
        assert!(n >= 89_000, "{pid:#x} : {n} images");
        assert!(heap / n as usize <= 16, "{pid:#x} : {heap} / {n}");
        assert_eq!(
            (pending, out.store().frame_gaps(u32::from(pid))),
            (0, 0),
            "{pid:#x}"
        );
        assert_eq!(out.store().committed_frames(u32::from(pid)), n, "{pid:#x}");
    }
    eprintln!(
        "mpts_long : VmHWM {} → {} Mio (+{} Mio)",
        before >> 20,
        after >> 20,
        (after - before) >> 20
    );
    assert!(after - before < 64 << 20, "+{} Mio", (after - before) >> 20);
    measured();
}

// ------------------------------------------------------------ syntaxe vidéo (M4)

/// Unités Annex B de `es` (octets après chaque code de début, zéros de fin ôtés).
fn annex_b_units(es: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= es.len() {
        if es[i..i + 3] == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(k, &s)| {
            let end = starts.get(k + 1).map_or(es.len(), |&n| n - 3);
            let u = &es[s..end];
            let last = u.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1);
            &u[..last]
        })
        .collect()
}

#[test]
fn param_sets_are_stored_with_their_frame() {
    let l = load("h264_720p_closed");
    let r = run_full(&l);
    let pid = main_video(&r.index);
    assert_eq!(entries(&r.index, pid).len(), 250);
    let store = r.index.store();
    let first = store.param_sets_at(u32::from(pid), 0).unwrap();
    assert_eq!(first, store.param_sets_at(u32::from(pid), 249).unwrap());
    let kinds: Vec<_> = first.iter().map(|p| (p.kind, p.id, p.decode_idx)).collect();
    assert_eq!(
        kinds,
        [
            (ma_core::ParamKind::Sps, 0, 0),
            (ma_core::ParamKind::Pps, 0, 0)
        ]
    );
    assert_eq!(first[1].dep, Some(first[0].serial));
    // Octets du flux : ceux de la 1re unité de ce type dans l'ES extrait par `ffmpeg`.
    let es = ffmpeg_es(&corpus_file("h264_720p_closed"));
    let units = annex_b_units(&es);
    for (row, ty) in first.iter().zip([7u8, 8]) {
        let unit = units.iter().find(|u| u[0] & 0x1F == ty).unwrap();
        assert_eq!(row.bytes.as_slice(), *unit, "type {ty}");
    }
    // Le 1er paquet vidéo porte le SPS : la ligne en donne l'offset.
    let first_video = packets_of(&l, pid)[0];
    assert_eq!(first[0].offset, first_video);
}

/// Aucun message de famille `Syntax` sur un TS sain du corpus (hors fichiers à défauts
/// injectés). Un flux pris en cours de GOP (`starts_mid_gop`) n'est pas sain : ses premières
/// tranches citent un PPS pas encore reçu, signalé une fois (D4 c), puis rien.
#[test]
fn clean_corpus_has_no_syntax_message() {
    let names: Vec<String> = corpus_names()
        .into_iter()
        .filter(|n| !manifest(n).big)
        .collect();
    assert!(names.len() >= 20, "{names:?}");
    for name in names {
        let r = run_full(&load(&name));
        let syn: Vec<_> = r
            .sink
            .messages
            .iter()
            .filter(|m| m.family == ma_core::Family::Syntax)
            .collect();
        if manifest(&name).has("starts_mid_gop") {
            let ids: Vec<_> = syn.iter().map(|m| (m.id, m.decode_idx)).collect();
            assert!(
                ids.len() == 1 && ids[0].0.ends_with("-pps-missing") && ids[0].1 == Some(0),
                "{name} : {ids:?}"
            );
            continue;
        }
        assert!(
            syn.is_empty(),
            "{name} : {} messages, {:?}",
            syn.len(),
            &syn[..syn.len().min(5)]
        );
    }
}

/// D13 : un créneau à octet de synchro faux suivi d'un paquet valide est lu quand son en-tête
/// est cohérent : l'index de `tr_sync` a toutes les images du manifeste.
#[test]
fn tr_sync_loses_no_picture() {
    let run = run_full(&load("tr_sync"));
    let pid = main_video(&run.index);
    let e = entries(&run.index, pid);
    assert_eq!(e.len() as u64, u64::from(manifest("tr_sync").frames));
    assert!(e.iter().all(|(_, a)| !a.damaged));
}

/// Index de `data` (corpus en mémoire), format et départ de `ts_tracks`.
fn index_ts_tracks(copies: usize) -> (Arc<TsIndex>, u64) {
    let l = load("ts_tracks");
    let one = l.data.len() as u64;
    let data = l.data.repeat(copies);
    let r = run_on(
        &MemSource::new(data),
        l.format,
        l.start,
        &IndexOptions::default(),
    );
    r.result.unwrap();
    (r.index, one)
}

/// Les segments vidéo portent leurs bornes en position : `start_offset ≤ last_offset`, et au
/// raccord de deux copies bout à bout le segment 0 finit avant le début du segment 1, à l'écart de
/// multiplexage près (2 s au débit moyen du fichier).
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn segments_have_byte_bounds() {
    let (idx, one) = index_ts_tracks(1);
    for s in idx.segments(0x100) {
        assert!(s.start_offset <= s.last_offset, "{s:?}");
        assert!(s.last_offset < one, "{s:?}");
    }
    let (idx, one) = index_ts_tracks(2);
    let segs = idx.segments(0x100);
    assert_eq!(segs.len(), 2, "{segs:?}");
    // Durée d'une copie : étendue du segment 0 (90 kHz) ; débit moyen en octets par seconde.
    let ticks = (segs[0].hi - segs[0].lo).cast_unsigned().max(90_000);
    let skew = 2 * one * 90_000 / ticks;
    assert!(
        segs[0].last_offset <= segs[1].start_offset + skew,
        "{segs:?} (écart toléré {skew})"
    );
    assert!(segs[0].last_offset < segs[1].last_offset);
}

/// Deux copies de `ts_tracks` bout à bout font deux époques du programme ; la seconde commence au
/// premier PCR de la seconde copie.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn concatenated_copies_make_two_epochs() {
    let (idx, one) = index_ts_tracks(1);
    let prog = idx.structure().programs[0].number;
    let single = idx.epochs(prog);
    assert_eq!(single.len(), 1, "{single:?}");
    assert_eq!(single[0].end_offset, None);
    assert_eq!(single[0].first_offset, 0);
    let first_pcr = first_pcr_offset("ts_tracks");
    let (idx, _) = index_ts_tracks(2);
    let eps = idx.epochs(prog);
    assert_eq!(eps.len(), 2, "{eps:?}");
    assert_eq!(eps[0].first_offset, 0);
    assert_eq!(eps[1].first_offset, one + first_pcr);
    assert_eq!(eps[0].end_offset, Some(eps[1].first_offset));
    assert_eq!(eps[1].end_offset, None);
}

/// Offset du premier PCR du fichier du corpus `name` (PID de PCR du premier programme).
fn first_pcr_offset(name: &str) -> u64 {
    let l = load(name);
    let r = run_on(
        &MemSource::new(l.data.clone()),
        l.format,
        l.start,
        &IndexOptions::default(),
    );
    r.result.unwrap();
    let pcr = r.index.structure().programs[0].pcr_pid.unwrap();
    let step = l.format.size() as u64;
    let sync = l.format.sync_offset();
    (l.start..l.data.len() as u64)
        .step_by(step as usize)
        .find(|&o| {
            let p = &l.data[o as usize + sync..];
            let pid = (u16::from(p[1] & 0x1F) << 8) | u16::from(p[2]);
            pid == pcr && p[3] & 0x20 != 0 && p[4] > 0 && p[5] & 0x10 != 0
        })
        .unwrap()
}

/// Débit variable, paquetage par rafales, déroulement 33 bits : un PCR qui avance moins que prévu
/// ou qui passe le 2^33 n'ouvre jamais d'époque (une fausse époque coupe les pistes en aval).
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn vbr_and_wrap_files_have_one_epoch_per_program() {
    for name in [
        "hevc_720p_main10",
        "h264_720p_closed",
        "hevc_720p_cut",
        "mpts_tracks",
        "mpts_3prog",
        "ts_tracks_wrap",
    ] {
        let l = load(name);
        let r = run_on(
            &MemSource::new(l.data.clone()),
            l.format,
            l.start,
            &IndexOptions::default(),
        );
        r.result.unwrap();
        let st = r.index.structure();
        assert!(!st.programs.is_empty(), "{name}");
        for p in &st.programs {
            let eps = r.index.epochs(p.number);
            assert_eq!(eps.len(), 1, "{name} programme {} : {eps:?}", p.number);
        }
    }
}

/// Entrées de la 1re vidéo de `name`, et le fichier.
fn video_entries(name: &str) -> (Loaded, Run, u16, Entries) {
    let l = load(name);
    let run = run_full(&l);
    let pid = main_video(&run.index);
    let e = entries(&run.index, pid);
    (l, run, pid, e)
}

/// `random_access` de chaque entrée : indicateur du paquet de début du PES, relevé ici paquet par
/// paquet, pour la 1re AU qui commence dans ce PES ; rien pour les suivantes.
#[test]
fn rai_per_access_unit() {
    for (name, grouped) in [
        ("ts_ref", false),
        ("ts_no_rai", false),
        ("h264_720p_pes_split", false),
        ("h264_720p_pes_grouped", true),
    ] {
        let (l, _run, pid, e) = video_entries(name);
        assert_eq!((l.format, l.start), (PacketFormat::Ts188, 0), "{name}");
        // Débuts de PES : offset du paquet, bit 6 des drapeaux du champ d'adaptation.
        let starts: Vec<(u64, bool)> = l
            .data
            .as_chunks::<188>()
            .0
            .iter()
            .zip((0u64..).step_by(188))
            .filter(|(p, _)| p[1] & 0x40 != 0 && u16::from_be_bytes([p[1] & 0x1F, p[2]]) == pid)
            .map(|(p, at)| (at, p[3] & 0x20 != 0 && p[4] > 0 && p[5] & 0x40 != 0))
            .collect();
        let mut taken = None;
        let mut want = Vec::new();
        for (_, a) in &e {
            let k = starts
                .iter()
                .rposition(|&(at, _)| at <= a.start.packet_offset)
                .unwrap();
            want.push((taken != Some(k)).then_some(starts[k].1));
            taken = Some(k);
        }
        let got: Vec<Option<bool>> = e.iter().map(|(_, a)| a.random_access).collect();
        assert_eq!(got, want, "{name}");
        assert_eq!(got.contains(&None), grouped, "{name}");
        assert_eq!(got.contains(&Some(true)), name != "ts_no_rai", "{name}");
        assert!(grouped || got.contains(&Some(false)), "{name}");
    }
}

/// Fins de séquence : celles des entrées dont les octets portent un NAL 10.
#[test]
fn ends_recorded() {
    let (l, _run, pid, e) = video_entries("h264_eos_middle");
    let src = MemSource::new(l.data.clone());
    let mut buf = Vec::new();
    let mut seen = Vec::new();
    for (f, a) in &e {
        read_es(&src, l.format, pid, a.start, a.end, &mut buf).unwrap();
        let has = |t| annex_b_units(&buf).iter().any(|u| u[0] & 0x1F == t);
        let (end_of_seq, end_of_stream) = (has(10), has(11));
        let want = ma_es::AuEnds {
            end_of_seq,
            end_of_stream,
        };
        assert_eq!(a.ends, want, "image {}", f.decode_idx);
        if end_of_seq {
            seen.push(f.decode_idx);
        }
    }
    assert_eq!(seen, [24]);
}

/// Points de reprise HEVC : points d'accès dont la fenêtre finit à l'image de POC
/// `recovery_poc_cnt` plus loin (24 : la dernière du rafraîchissement) ; approchés
/// (`exact_match_flag` = 0), ce ne sont pas des départs de décodage.
#[ma_trace::covers("SYN.HEVC.RECOVERY.01")]
#[test]
fn hevc_recovery_is_rap() {
    let (_, _run, _, e) = video_entries("hevc_recovery");
    assert_eq!(e.len(), 100);
    let recovery = RapKind::Recovery {
        pres_span: 24,
        broken_link: false,
        exact: false,
    };
    for (f, _) in &e {
        let want = match f.decode_idx {
            0 => e[0].0.rap,
            25 | 50 | 75 => recovery,
            _ => RapKind::None,
        };
        assert_eq!(f.rap, want, "image {}", f.decode_idx);
        assert_eq!(f.leading, Leading::None, "image {}", f.decode_idx);
    }
    assert!(matches!(e[0].0.rap, RapKind::Idr | RapKind::Cra));
}

/// Débuts de PES du PID, relevés paquet par paquet : (offset du paquet, `PTS_DTS_flags`, PTS).
fn pes_stamps(data: &[u8], pid: u16) -> Vec<(u64, u8, Option<i64>)> {
    data.as_chunks::<188>()
        .0
        .iter()
        .zip((0u64..).step_by(188))
        .filter(|(p, _)| p[1] & 0x40 != 0 && u16::from_be_bytes([p[1] & 0x1F, p[2]]) == pid)
        .map(|(p, at)| {
            let pes = if p[3] & 0x20 == 0 {
                &p[4..]
            } else {
                &p[5 + usize::from(p[4])..]
            };
            assert_eq!(pes[..3], [0, 0, 1]);
            let v = |i: usize| i64::from(pes[9 + i]);
            let flags = pes[7] >> 6;
            let pts = (flags & 2 != 0).then(|| {
                (v(0) >> 1 & 7) << 30 | v(1) << 22 | (v(2) >> 1) << 15 | v(3) << 7 | v(4) >> 1
            });
            (at, flags, pts)
        })
        .collect()
}

/// Présence de PTS et DTS de chaque entrée, d'après un lecteur naïf des en-têtes PES.
#[test]
fn stamp_flags_match_naive_reader() {
    let (mut both, mut alone) = (0, 0);
    for (name, grouped) in [
        ("ts_ref", false),
        ("mpeg2_576i_closed", false),
        ("h264_720p_pes_split", false),
        ("h264_720p_pes_grouped", true),
    ] {
        let (l, _run, pid, e) = video_entries(name);
        let pes = pes_stamps(&l.data, pid);
        let mut taken = None;
        for (f, a) in &e {
            let k = pes
                .iter()
                .rposition(|p| p.0 <= a.start.packet_offset)
                .unwrap();
            let mut want = StampFlags::NONE;
            if taken != Some(k) {
                want = want.with(StampFlags::OWN_PES);
                for (bit, flag) in [(2, StampFlags::PTS), (1, StampFlags::DTS)] {
                    if pes[k].1 & bit != 0 {
                        want = want.with(flag);
                    }
                }
                if let Some(pts) = pes[k].2 {
                    assert_eq!(a.pts_raw.rem_euclid(WRAP), pts, "{name} {}", f.decode_idx);
                }
            }
            taken = Some(k);
            assert_eq!(a.stamps, want, "{name} {}", f.decode_idx);
            assert_eq!(a.stamps.pts(), !a.pts_estimated, "{name} {}", f.decode_idx);
            both += usize::from(a.stamps.dts());
            alone += usize::from(a.stamps.pts() && !a.stamps.dts());
        }
        let inside = e.iter().any(|(_, a)| !a.stamps.own_pes());
        assert_eq!(inside, grouped, "{name}");
    }
    assert!(both > 0 && alone > 0, "{both} {alone}");
}

/// AU MPEG-2 intra : en-têtes de séquence et de GOP, image I, tranche de `len` octets.
fn intra_au(len: usize) -> Vec<u8> {
    let mut v = vec![
        0, 0, 1, 0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18,
    ];
    v.extend([0, 0, 1, 0xB5, 0x14, 0x82, 0x00, 0x01, 0x00, 0x00]);
    v.extend([0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x40]);
    v.extend([0, 0, 1, 0x00, 0x00, 0x0F, 0xFF, 0xF8]);
    v.extend([0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF3, 0x80, 0x80]);
    v.extend([0, 0, 1, 0x01]);
    v.resize(v.len() + len, 0x5A);
    v
}

/// TS d'une vidéo MPEG-2 intra à 25 images/s, d'horodatages donnés image par image.
fn stamped(stamps: &[StampFlags]) -> Loaded {
    stamped_aus(3600, stamps.iter().map(|&s| (intra_au(400), s)))
}

/// TS des AU données, espacées de `step` (90 kHz) ; PTS de la 1re : 93 600.
fn stamped_aus(step: i64, aus: impl IntoIterator<Item = (Vec<u8>, StampFlags)>) -> Loaded {
    let aus = (0i64..)
        .zip(aus)
        .map(|(i, (bytes, stamps))| TestAu {
            bytes,
            pts: 93_600 + step * i,
            dts: stamps.dts().then_some(90_000 + step * i),
            stamps,
        })
        .collect();
    let (data, _) = TstdMux::constant(1_504_000)
        .video(Codec::Mpeg2, aus)
        .build();
    Loaded {
        data,
        format: PacketFormat::Ts188,
        start: 0,
    }
}

/// `PTS_DTS_flags` = 01 est gardé tel quel : ni PTS ni DTS, et distinct de 00.
#[test]
fn forbidden_flags_kept() {
    let own = StampFlags::OWN_PES;
    let both = own.with(StampFlags::PTS).with(StampFlags::DTS);
    let want = [
        both,
        own.with(StampFlags::PTS),
        own.with(StampFlags::FORBIDDEN),
        own,
        both,
        both,
    ];
    let r = run_full(&stamped(&want));
    let e = entries(&r.index, VIDEO_PID);
    let got: Vec<StampFlags> = e.iter().map(|(_, a)| a.stamps).collect();
    assert_eq!(got, want);
    let estimated: Vec<bool> = e.iter().map(|(_, a)| a.pts_estimated).collect();
    assert_eq!(estimated, [false, false, true, true, false, false]);
}

/// Une AU qui suit une autre dans son PES n'a pas d'horodatage à elle.
#[test]
fn au_inside_pes_has_no_own_stamp() {
    let own = StampFlags::OWN_PES.with(StampFlags::PTS);
    let want = [own, StampFlags::NONE, own, StampFlags::NONE, own, own];
    let r = run_full(&stamped(&want));
    let e = entries(&r.index, VIDEO_PID);
    let got: Vec<StampFlags> = e.iter().map(|(_, a)| a.stamps).collect();
    assert_eq!(got, want);
}

/// Paire de champs MPEG-2 : horodatages du 2e champ seulement si le 1er n'a pas de PTS, valeur
/// interdite de l'un ou de l'autre, début de PES du 1er seul.
#[test]
fn field_pair_stamps() {
    let field = |bottom: bool| {
        let mut v = intra_au(400);
        let at = v.windows(3).position(|w| w == [0x8F, 0xFF, 0xF3]).unwrap();
        v[at + 2] = if bottom { 0xF2 } else { 0xF1 };
        // Le 2e champ n'a ni en-tête de séquence ni GOP.
        if bottom { v.split_off(at - 12) } else { v }
    };
    let none = StampFlags::NONE;
    let own = StampFlags::OWN_PES;
    let pts = own.with(StampFlags::PTS);
    let both = pts.with(StampFlags::DTS);
    let bad = own.with(StampFlags::FORBIDDEN);
    // (1er champ, 2e champ, entrée, rang du champ dont vient le PTS).
    let cases = [
        (both, both, both, Some(0)),
        (own, both, both, Some(1)),
        (pts, both, pts, Some(0)),
        (pts, bad, pts.with(StampFlags::FORBIDDEN), Some(0)),
        (bad, pts, pts.with(StampFlags::FORBIDDEN), Some(1)),
        (both, none, both, Some(0)),
        (none, pts, StampFlags::PTS, Some(1)),
        (own, own, own, None),
        (both, both, both, Some(0)),
    ];
    let l = stamped_aus(
        1800,
        cases
            .iter()
            .flat_map(|c| [(field(false), c.0), (field(true), c.1)]),
    );
    let r = run_full(&l);
    let e = entries(&r.index, VIDEO_PID);
    assert_eq!(e.len(), cases.len());
    for (i, ((_, a), (_, _, want, dated))) in (0i64..).zip(e.iter().zip(cases)) {
        assert_eq!((a.fields, a.stamps), (2, want), "paire {i}");
        assert_eq!(a.pts_estimated, dated.is_none(), "paire {i}");
        if let Some(k) = dated {
            assert_eq!(a.pts_raw, 93_600 + 1800 * (2 * i + k), "paire {i}");
        }
    }
}

/// Une perte entre le début d'un PES et la 1re AU retrouvée retire à celle-ci les horodatages du
/// PES, qui sont peut-être ceux d'une AU perdue ; une perte juste avant le PES ne change rien.
#[test]
fn loss_after_the_pes_start_drops_its_stamps() {
    let none = StampFlags::NONE;
    let both = StampFlags::OWN_PES
        .with(StampFlags::PTS)
        .with(StampFlags::DTS);
    // 2e PES : 200 octets de la dernière tranche d'avant, une AU, puis une autre. Son 1er paquet
    // finit dans ces 200 octets, le 2e porte tous les en-têtes de l'AU.
    let tail = [vec![0x5A; 200], intra_au(400)].concat();
    let aus = [
        (intra_au(400), both),
        (tail, both),
        (intra_au(400), none),
        (intra_au(400), both),
        (intra_au(400), both),
    ];
    let l = stamped_aus(3600, aus);
    let stamps = |e: &Entries| e.iter().map(|(_, a)| a.stamps).collect::<Vec<_>>();
    let damaged = |e: &Entries| e.iter().map(|(_, a)| a.damaged).collect::<Vec<_>>();
    let packets = packets_of(&l, VIDEO_PID);
    let second = |e: &Entries| {
        let at = packets.iter().position(|&o| o == e[1].1.pes_packet);
        at.unwrap()
    };

    let full = entries(&run_full(&l).index, VIDEO_PID);
    assert_eq!(stamps(&full), [both, both, none, both, both]);
    let k = second(&full);
    assert_eq!(full[1].1.start.packet_offset, packets[k + 1]);

    // En-têtes de l'AU perdus : elle est comptée, et la suivante du même PES n'en prend pas les
    // horodatages.
    let (_, got) = index_without_packet(&l, packets[k + 1]);
    assert_eq!(stamps(&got), [both, none, none, both, both]);
    assert_eq!(damaged(&got), [true, true, false, false, false]);
    assert!(matches!(got[1].1.integrity, Integrity::StartLost(_)));
    // Deux places vides, et une image reçue sans PTS : on ne sait laquelle est à elle.
    assert_eq!(got[1].1.pts_source, StampSource::Unknown);
    for (f, a) in &got {
        assert_eq!(a.stamps.pts(), !a.pts_estimated, "{}", f.decode_idx);
    }

    // Dernier paquet du PES d'avant perdu : horodatages gardés.
    let last = packets[packets
        .iter()
        .position(|&o| o == full[4].1.pes_packet)
        .unwrap()
        - 1];
    let (_, got) = index_without_packet(&l, last);
    assert_eq!(stamps(&got), [both, both, none, both, both]);
    assert_eq!(damaged(&got), [false, false, false, true, false]);
}

/// `packet_span` : du paquet de début à celui du dernier octet, compté en paquets, même quand des
/// octets étrangers les séparent.
#[test]
fn packet_span_counts_packets() {
    let (l, _run, pid, want) = video_entries("ts_ref");
    for (f, a) in &want {
        let bytes = a.end.packet_offset - a.start.packet_offset;
        assert_eq!(u64::from(a.packet_span) * 188, bytes, "{}", f.decode_idx);
    }
    let (l204, _run, _, other) = video_entries("ts204_h264");
    assert_eq!(l204.format.size(), 204);
    for (f, a) in &other {
        let bytes = a.end.packet_offset - a.start.packet_offset;
        assert_eq!(u64::from(a.packet_span) * 204, bytes, "{}", f.decode_idx);
    }
    let (k, long) = want
        .iter()
        .enumerate()
        .find(|(i, (_, a))| *i > 10 && a.packet_span > 8)
        .unwrap();
    let at = (long.1.start.packet_offset + 4 * 188) as usize;
    let mut data = l.data.clone();
    data.splice(at..at, [0u8; 1000]);
    let r = run_full(&Loaded { data, ..l });
    let got = entries(&r.index, pid);
    let spans = |e: &Entries| e.iter().map(|(_, a)| a.packet_span).collect::<Vec<_>>();
    assert_eq!(spans(&got), spans(&want));
    let a = &got[k].1;
    let bytes = a.end.packet_offset - a.start.packet_offset;
    assert_eq!(bytes, u64::from(a.packet_span) * 188 + 1000);
}

/// Trames affichées, en ordre de présentation : 3:2, champs et images codés.
#[test]
fn pulldown_fields() {
    let shown = |name: &str| {
        let (_, _run, _, mut e) = video_entries(name);
        e.sort_by_key(|(f, _)| f.pres_idx);
        e.iter().map(|(_, a)| a.display_fields).collect::<Vec<_>>()
    };
    let pulldown = shown("mpeg2_pulldown");
    assert_eq!(pulldown.len(), 130);
    for (i, &n) in pulldown.iter().enumerate() {
        assert_eq!(n, if i % 2 == 0 { 3 } else { 2 }, "image {i}");
    }
    for (name, want) in [
        ("ts_ref", 2),
        ("mpeg2_576i_closed", 2),
        ("h264_hrd_cbr", 2),
        ("hevc_hrd_vbr", 2),
        ("hevc_interlaced_fields", 1),
        ("hevc_interlaced_frames", 2),
    ] {
        let got = shown(name);
        assert!(got.iter().all(|&n| n == want), "{name} : {got:?}");
    }
}

/// Mode « trick » : lu dans l'en-tête du PES, pour toutes ses images et elles seules.
#[test]
fn trick_mode_of_its_pictures_only() {
    let own = StampFlags::OWN_PES.with(StampFlags::PTS);
    let trick = own.with(StampFlags::TRICK);
    let r = run_full(&stamped(&[own, trick, StampFlags::NONE, own, own]));
    let e = entries(&r.index, VIDEO_PID);
    let got: Vec<StampFlags> = e.iter().map(|(_, a)| a.stamps).collect();
    assert_eq!(got, [own, trick, StampFlags::TRICK, own, own]);
}

/// Vidéo et audio au débit constant : fichier entier.
fn multiplexed(edit: impl FnOnce(TstdMux) -> TstdMux) -> Vec<u8> {
    let own = StampFlags::OWN_PES.with(StampFlags::PTS);
    let aus = (0i64..75)
        .map(|i| TestAu {
            bytes: intra_au(1_000),
            pts: 90_000 + 3_600 * i,
            dts: None,
            stamps: own,
        })
        .collect();
    edit(
        TstdMux::constant(1_504_000)
            .video(Codec::Mpeg2, aus)
            .audio(100, 0),
    )
    .build()
    .0
}

fn loaded(data: Vec<u8>) -> Loaded {
    Loaded {
        data,
        format: PacketFormat::Ts188,
        start: 0,
    }
}

fn pid_at(data: &[u8], packet: usize) -> u16 {
    let p = &data[packet * 188..];
    u16::from_be_bytes([p[1] & 0x1F, p[2]])
}

/// Une perte est notée sur tout PID, avec le dernier paquet d'avant et le premier d'après.
#[test]
fn losses_are_noted_on_every_pid() {
    let whole = multiplexed(|m| m);
    let r = run_full(&loaded(whole.clone()));
    assert_eq!(r.index.losses(), []);
    for pid in [VIDEO_PID, AUDIO_PID, 0] {
        // Un paquet du PID, au milieu du flux, avec charge utile.
        let n = whole.len() / 188;
        let of_pid = |k: &usize| pid_at(&whole, *k) == pid;
        let lost = (n / 2..n).find(of_pid).unwrap();
        let before = (0..lost).rev().find(of_pid).unwrap();
        let after = (lost + 1..n).find(of_pid).unwrap();
        let mut data = whole.clone();
        data.drain(lost * 188..(lost + 1) * 188);
        let want = Loss {
            pid: Some(pid),
            before: before as u64,
            packet: after as u64 - 1,
            offset: (after as u64 - 1) * 188,
        };
        assert_eq!(run_full(&loaded(data)).index.losses(), [want]);

        // Répété une fois : ce n'est pas une perte. Deux fois : c'en est une.
        let twin = whole[lost * 188..(lost + 1) * 188].to_vec();
        let mut data = whole.clone();
        data.splice(lost * 188..lost * 188, twin.clone());
        assert_eq!(run_full(&loaded(data.clone())).index.losses(), []);
        data.splice(lost * 188..lost * 188, twin);
        assert_eq!(run_full(&loaded(data)).index.losses().len(), 1);
    }
}

/// Bourrage : aucun compteur à suivre. Octets perdus hors de la grille : une perte, sans PID.
#[test]
fn lost_sync_is_a_loss() {
    let mut data = multiplexed(|m| m);
    let n = data.len() / 188;
    let null = (n / 2..n).find(|k| pid_at(&data, *k) == 0x1FFF).unwrap();
    data.drain(null * 188..null * 188 + 100);
    let losses = run_full(&loaded(data)).index.losses();
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(losses[0].pid, None);
}

/// Une annonce portée par un paquet sans PCR vaut pour le PCR suivant du PID.
#[test]
fn announcement_without_pcr_reaches_the_next_pcr() {
    let mut data = multiplexed(|m| m.discontinuity_at(700, 180_000));
    let announced = |data: &[u8]| {
        let r = run_full(&loaded(data.to_vec()));
        let rows = r.index.store().pcrs(PCR_PID, 0, u64::MAX).unwrap();
        rows.iter()
            .filter(|p| p.discontinuity)
            .map(|p| p.packet_index)
            .collect::<Vec<_>>()
    };
    let at = announced(&data);
    assert_eq!(at.len(), 1);
    // Le paquet annonceur perd son PCR, pas son annonce.
    let p = usize::try_from(at[0]).unwrap() * 188;
    assert_eq!(data[p + 5], 0x90);
    data[p + 5] = 0x80;
    let next = announced(&data);
    assert_eq!(next.len(), 1);
    assert!(next[0] > at[0]);
}

/// PID du PCR d'une vidéo, selon la position.
#[test]
fn pcr_pid_of_a_video() {
    let r = run_full(&loaded(multiplexed(|m| m)));
    let list = r.index.pcr_pids(VIDEO_PID);
    assert_eq!(
        list.iter().map(|p| p.1).collect::<Vec<_>>(),
        [Some(PCR_PID)]
    );
    assert_eq!(r.index.pcr_pids(AUDIO_PID), []);
}

/// Lecture par blocs : les mêmes entrées qu'une à une, sans dépasser l'index.
#[test]
fn block_read_matches_single_reads() {
    let r = run_full(&loaded(multiplexed(|m| m)));
    let one = entries(&r.index, VIDEO_PID);
    let block = |range| {
        r.index
            .aus_on(ReadLane::Analysis, VIDEO_PID, range)
            .unwrap()
    };
    let n = u32::try_from(one.len()).unwrap();
    let all: Vec<_> = one.iter().map(|e| e.1).collect();
    assert_eq!(block(0..n), all);
    assert_eq!(block(10..20), all[10..20]);
    assert_eq!(block(70..500), all[70..]);
    assert_eq!(block(n..n + 1), []);
    assert_eq!(r.index.aus_on(ReadLane::Analysis, 0x55, 0..5).unwrap(), []);
}

/// Durée exacte des trames, que `duration` arrondit en 90 kHz.
#[test]
fn audio_units_carry_their_samples() {
    for rate in [48_000, 44_100] {
        let (data, _) = TstdMux::constant(1_504_000).audio_at(rate, 50, 0).build();
        let r = run_full(&loaded(data));
        let units = r.index.store().units(u32::from(AUDIO_PID), 0..100).unwrap();
        assert_eq!(units.len(), 50);
        // 48 kHz : 2 160 ticks justes, rien de plus à ranger. 44,1 kHz : 2 351,02.
        let rounded = Samples { count: 1152, rate };
        let whole = Samples {
            count: 2_160,
            rate: 90_000,
        };
        let (kept, exact) = if rate == 48_000 {
            (None, whole)
        } else {
            (Some(rounded), rounded)
        };
        for u in &units {
            assert_eq!((u.samples, u.exact_duration()), (kept, Some(exact)));
        }
    }
}
