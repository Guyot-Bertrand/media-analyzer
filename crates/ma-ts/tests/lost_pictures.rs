//! Images au début perdu : chaque amputation d'un flux est comparée à la carte de ses images avant
//! l'amputation (`ma_testkit::cut`, qui ne partage aucun code avec l'indexeur).

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation)]

mod common;

use std::collections::BTreeSet;

use common::index_bytes;
use ma_core::{
    Codec, CountDoubt, DependsOn, Family, FrameEntry, Integrity, Leading, LostCount, LostStart,
    LostWhy, Message, Param, PictureType, RapKind, Severity, StampSource, VecSink,
};
use ma_es::framer;
use ma_io::testing::MemSource;
use ma_testkit::corpus_file;
use ma_testkit::cut::{
    SourcePicture, coded_pictures, cut_before, drop_packets, paired_fields, picture_map, scramble,
    split_heads,
};
use ma_testkit::tstd_mux::VIDEO_PID;
use ma_trace::covers;
use ma_ts::{
    AuInfo, EsMap, IndexOptions, PacketFormat, PacketScanner, PesAssembler, ScanEvent, TsIndex,
    VideoIndex,
};

const MESSAGE: &str = "ts-picture-start-lost";

/// Vidéos servant de base aux amputations.
const BASES: [&str; 12] = [
    "h264_720p_nob",
    "h264_720p_closed",
    "h264_720p_recovery",
    "h264_720p_pes_grouped",
    "h264_720p_pes_split",
    "h264_720p_pts_wrap",
    "hevc_720p_main10",
    "hevc_720p_open_gop",
    "mpeg2_576i_closed",
    "mpeg2_576i_open",
    "mpeg2_pulldown",
    "ts_no_aud",
];

/// Une vidéo par codec et par structure de GOP, dont chaque image a son PES.
const ONE_PES_EACH: [&str; 7] = [
    "h264_720p_nob",
    "h264_720p_recovery",
    "h264_720p_closed",
    "hevc_720p_main10",
    "hevc_720p_open_gop",
    "mpeg2_576i_closed",
    "ts_no_aud",
];

struct Got {
    entry: FrameEntry,
    au: AuInfo,
}

impl Got {
    fn start_lost(&self) -> Option<LostStart> {
        match self.au.integrity {
            Integrity::StartLost(l) => Some(l),
            _ => None,
        }
    }
}

fn load(name: &str) -> Vec<u8> {
    std::fs::read(corpus_file(name)).unwrap()
}

/// Entrées de la vidéo de `ts`, en ordre de décodage, et messages.
fn indexed(ts: Vec<u8>) -> (TsIndex, Vec<Got>, VecSink) {
    index_of(ts, &IndexOptions::default())
}

fn indexed_with(ts: Vec<u8>, opts: &IndexOptions) -> (Vec<Got>, VecSink) {
    let (_, got, sink) = index_of(ts, opts);
    (got, sink)
}

fn index_of(ts: Vec<u8>, opts: &IndexOptions) -> (TsIndex, Vec<Got>, VecSink) {
    let (idx, sink) = index_bytes(ts, opts);
    let n = idx
        .with_video(VIDEO_PID, ma_ts::VideoIndex::published)
        .unwrap();
    let got = (0..n)
        .map(|i| Got {
            entry: idx.with_video(VIDEO_PID, |v| v.entry(i)).flatten().unwrap(),
            au: idx.au(VIDEO_PID, i).unwrap().unwrap(),
        })
        .collect();
    (idx, got, sink)
}

/// `ts` sans `packets`, dont l'absence doit se voir au compteur.
fn amputated(ts: &[u8], packets: &[u64]) -> Vec<u8> {
    assert!(!packets.is_empty() && !packets.len().is_multiple_of(16));
    let out = drop_packets(ts, packets);
    assert_eq!(out.len(), ts.len() - packets.len() * 188);
    out
}

fn lost(got: &[Got]) -> Vec<usize> {
    (0..got.len())
        .filter(|&i| got[i].start_lost().is_some())
        .collect()
}

fn reports(sink: &VecSink) -> Vec<&Message> {
    sink.messages.iter().filter(|m| m.id == MESSAGE).collect()
}

/// Numéros et horodatages de toutes les images, égaux à ceux du flux intact.
fn assert_all_there(got: &[Got], intact: &[SourcePicture], what: &str) {
    assert_eq!(got.len(), intact.len(), "{what} : nombre d'images");
    for (g, s) in got.iter().zip(intact) {
        assert_eq!(
            (g.entry.pres_idx, g.au.pts_raw, g.au.dts),
            (s.pres, s.pts, Some(s.dts)),
            "{what} : image {}",
            s.decode
        );
    }
}

/// `k` est la seule image au début perdu, avec `packets` paquets perdus (dits modulo 16, comme le
/// compteur) ; ses voisines sont entières.
fn assert_only_start_lost(got: &[Got], sink: &VecSink, k: usize, packets: usize, what: &str) {
    let packets = packets % 16;
    assert_eq!(lost(got), [k], "{what}");
    let g = &got[k];
    assert_eq!(
        g.start_lost().unwrap(),
        LostStart {
            why: LostWhy::SliceStart,
            count: LostCount::One,
            packets: Some(packets as u8),
        },
        "{what}"
    );
    assert_eq!(
        (g.entry.picture, g.entry.rap, g.entry.leading),
        (PictureType::Unknown, RapKind::None, Leading::None),
        "{what}"
    );
    assert!(g.entry.start_lost && g.au.damaged, "{what}");
    assert_eq!(g.au.pts_source, StampSource::Read, "{what}");
    assert_eq!(g.au.depends_on, None, "{what}");
    let damaged: Vec<usize> = (0..got.len()).filter(|&i| got[i].au.damaged).collect();
    assert_eq!(damaged, [k], "{what} : voisines abîmées");
    let m = reports(sink);
    assert_eq!(m.len(), 1, "{what}");
    assert_eq!(
        (m[0].severity, m[0].family, m[0].decode_idx, m[0].pid),
        (
            Severity::Warning,
            Family::Video,
            Some(k as u32),
            Some(VIDEO_PID)
        ),
        "{what}"
    );
    assert_eq!(
        m[0].params,
        [
            ("pid", Param::Pid(VIDEO_PID)),
            ("bytes", Param::UInt(u64::from(g.au.size))),
            ("packets", Param::UInt(packets as u64)),
        ],
        "{what}"
    );
    assert!(
        sink.messages.iter().all(|m| m.id != "ts-au-no-pts"),
        "{what}"
    );
}

/// Première, dernière, et une image de chaque type au milieu du flux.
fn chosen(map: &[SourcePicture]) -> Vec<usize> {
    let mut out = BTreeSet::from([0, map.len() - 1]);
    for kind in ['I', 'P', 'B'] {
        out.extend((map.len() / 3..map.len()).find(|&i| map[i].kind == kind));
    }
    out.into_iter().collect()
}

#[covers("LOST.PIC.01")]
#[test]
fn pes_received_slice_start_lost() {
    for name in ONE_PES_EACH {
        let ts = split_heads(&load(name), VIDEO_PID);
        let map = picture_map(&ts, VIDEO_PID);
        for k in chosen(&map) {
            let p = &map[k];
            let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
            assert!(slice >= 1, "{name}, image {k} : tranche dans le 1er paquet");
            // Du 2e paquet à celui du début de tranche, puis jusqu'à 4 paquets, sans vider l'image.
            let counts = BTreeSet::from([slice, 1, 2, 3, 4]);
            for n in counts
                .into_iter()
                .filter(|&n| n >= slice && n + 1 < p.packets.len())
            {
                let what = format!("{name}, image {k} ({}), {n} paquets", p.kind);
                let cut = amputated(&ts, &p.packets[1..=n]);
                let (idx, got, sink) = indexed(cut.clone());
                assert_all_there(&got, &map, &what);
                assert_only_start_lost(&got, &sink, k, n, &what);
                // Ses octets : ce qui reste d'elle, et rien des autres.
                let g = &got[k].au;
                assert!(g.size > 0 && g.pes_packet == p.packets[0] * 188, "{what}");
                // Relue seule, elle a les mêmes octets et la même perte.
                let (mut buf, mut map) = (Vec::new(), EsMap::default());
                idx.read_entry(&MemSource::new(cut), VIDEO_PID, g, &mut buf, &mut map)
                    .unwrap();
                assert_eq!(buf.len(), g.size as usize, "{what}");
                let after = p.packets[n + 1] - n as u64;
                assert_eq!(map.loss_packet(), Some(after), "{what}");
            }
        }
    }
}

#[covers("LOST.PIC.01")]
#[test]
fn pes_header_packet_alone() {
    for name in ONE_PES_EACH {
        let ts = split_heads(&load(name), VIDEO_PID);
        let map = picture_map(&ts, VIDEO_PID);
        // Pas la dernière : rien ne révèle une perte que rien ne suit. Ni 16 n paquets, que le
        // compteur ne montre pas, ni 16 n + 15 : le paquet suivant passe pour un doublon.
        let shown = |p: &SourcePicture| (1..15).contains(&((p.packets.len() - 1) % 16));
        let mut tried = 0;
        for kind in ['I', 'P', 'B'] {
            let Some(k) = (1..map.len() - 1).find(|&i| map[i].kind == kind && shown(&map[i]))
            else {
                continue;
            };
            tried += 1;
            let rest = &map[k].packets[1..];
            let what = format!("{name}, image {k} ({kind}), {} paquets", rest.len());
            let (idx, got, sink) = indexed(amputated(&ts, rest));
            assert_all_there(&got, &map, &what);
            assert_only_start_lost(&got, &sink, k, rest.len(), &what);
            // La position de l'image reste la sienne.
            let at = got[k].au.start.packet_offset;
            assert_eq!(at, map[k].packets[0] * 188, "{what}");
            let found = idx
                .frame_of(ma_store::ReadLane::Query, VIDEO_PID, at, true)
                .unwrap();
            assert_eq!(found, ma_ts::FrameLookup::Frame(k as u32), "{what}");
        }
        assert!(tried > 0, "{name}");
    }
}

/// Un seul PES, au début de tranche perdu : une image, même si aucune autre n'est lue.
#[covers("LOST.PIC.01")]
#[test]
fn the_only_picture_is_kept() {
    for name in ["ts_no_aud", "mpeg2_576i_closed", "h264_720p_nob"] {
        let ts = split_heads(&load(name), VIDEO_PID);
        let map = picture_map(&ts, VIDEO_PID);
        let p = &map[0];
        let end = map[1].packets[0] as usize * 188;
        let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
        let (_, got, sink) = indexed(amputated(&ts[..end], &p.packets[1..=slice]));
        assert_eq!((got.len(), got[0].au.pts_raw), (1, p.pts), "{name}");
        assert_only_start_lost(&got, &sink, 0, slice, name);
    }
}

/// Sans délimiteur, l'image dont le début est dans le PES reçu mais pas sa tranche est close au PES
/// suivant.
#[covers("LOST.PIC.01")]
#[test]
fn no_aud_closes_at_the_pes() {
    let ts = load("ts_no_aud");
    let map = picture_map(&ts, VIDEO_PID);
    let mut tried = 0;
    for (k, p) in map.iter().enumerate() {
        let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
        if slice == 0 || slice + 1 >= p.packets.len() {
            continue;
        }
        tried += 1;
        let what = format!("image {k}");
        let (_, got, sink) = indexed(amputated(&ts, &p.packets[slice..=slice]));
        assert_all_there(&got, &map, &what);
        assert_only_start_lost(&got, &sink, k, 1, &what);
    }
    assert!(tried > 0);
}

/// Une autre tranche lue après le délimiteur (H.264), ou un en-tête d'image lu (MPEG-2) : « abîmée ».
#[covers("LOST.PIC.01")]
#[test]
fn other_slice_read_stays_damaged() {
    let h264 = split_heads(&load("h264_eos_middle"), VIDEO_PID);
    let mpeg2 = load("mpeg2_576i_closed");
    for (name, ts) in [("h264_eos_middle", h264), ("mpeg2_576i_closed", mpeg2)] {
        let map = picture_map(&ts, VIDEO_PID);
        let (_, intact, _) = indexed(ts.clone());
        for kind in ['I', 'P'] {
            // Assez de paquets pour que la perte laisse la fin de l'image, donc une autre tranche.
            let k = (10..map.len())
                .find(|&i| map[i].kind == kind && map[i].packets.len() >= 6)
                .unwrap();
            let p = &map[k];
            let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
            let what = format!("{name}, image {k} ({kind})");
            let (_, got, sink) = indexed(amputated(&ts, &p.packets[1..=slice.max(1)]));
            assert_all_there(&got, &map, &what);
            assert_eq!(got[k].au.integrity, Integrity::Damaged, "{what}");
            assert_eq!(got[k].entry.picture, intact[k].entry.picture, "{what}");
            assert!(lost(&got).is_empty() && reports(&sink).is_empty(), "{what}");
        }
    }
}

/// Perte des paquets `gone` de `ts` (un par image touchée), dont `map` donne les images et `real` les
/// PTS ; rend le nombre d'images au début perdu.
fn lone_losses(
    name: &str,
    ts: &[u8],
    map: &[SourcePicture],
    real: &BTreeSet<i64>,
    gone: &[u64],
) -> usize {
    let (_, got, _) = indexed(amputated(ts, gone));
    let n = got.len();
    assert!(n <= map.len(), "{name}, paquets {gone:?} : {n} images");
    let k = lost(&got);
    assert!(k.len() <= gone.len(), "{name}, paquets {gone:?} : {k:?}");
    for g in got.iter().filter(|g| !g.au.pts_estimated) {
        assert!(real.contains(&g.au.pts_raw), "{name}, paquets {gone:?}");
    }
    k.len()
}

/// PES qui ne commencent pas sur une image : une perte n'en coupe jamais une en deux.
#[covers("LOST.PIC.01")]
#[test]
fn unaligned_pes_never_split_a_picture() {
    for name in ["h264_720p_pes_split", "h264_720p_pes_grouped"] {
        let ts = load(name);
        let end = picture_map(&ts, VIDEO_PID)[45].packets[0] as usize * 188;
        let ts = &ts[..end];
        let map = picture_map(ts, VIDEO_PID);
        let real: BTreeSet<i64> = map.iter().map(|m| m.pts).collect();
        // Chaque paquet des 40 premières images est perdu une fois ; une indexation en essaie un par
        // image, de cinq en cinq images : ces pertes ne se touchent pas.
        let most = map[..40].iter().map(|m| m.packets.len()).max().unwrap();
        let runs: Vec<Vec<u64>> = (0..5)
            .flat_map(|first| (0..most).map(move |j| (first, j)))
            .map(|(first, j)| {
                let hit = map[..40].iter().skip(first).step_by(5);
                hit.filter_map(|m| m.packets.get(j).copied()).collect()
            })
            .filter(|gone: &Vec<u64>| !gone.is_empty())
            .collect();
        let tried: BTreeSet<u64> = runs.iter().flatten().copied().collect();
        let all: BTreeSet<u64> = map[..40].iter().flat_map(|m| m.packets.clone()).collect();
        assert!(tried == all && all.len() > 200, "{name}");
        let starts: usize = std::thread::scope(|s| {
            let threads: Vec<_> = runs
                .chunks(runs.len().div_ceil(8))
                .map(|part| {
                    let (map, real) = (&map, &real);
                    s.spawn(move || {
                        part.iter()
                            .map(|gone| lone_losses(name, ts, map, real, gone))
                            .sum::<usize>()
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).sum()
        });
        // L'essai touche bien des débuts de tranche.
        assert!(starts > 0, "{name}");
    }
}

#[covers("LOST.MSG.01")]
#[test]
fn scrambled_never_start_lost() {
    for name in ONE_PES_EACH {
        let ts = split_heads(&load(name), VIDEO_PID);
        let map = picture_map(&ts, VIDEO_PID);
        for k in chosen(&map) {
            let p = &map[k];
            let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
            for hidden in [&p.packets[1..=slice], &p.packets[1..]] {
                let mut cut = ts.clone();
                scramble(&mut cut, hidden);
                let untouched = cut == ts;
                assert!(!untouched);
                let (_, got, sink) = indexed(cut);
                let what = format!("{name}, image {k}, {} paquets", hidden.len());
                assert!(lost(&got).is_empty() && reports(&sink).is_empty(), "{what}");
                assert!(
                    sink.messages.iter().any(|m| m.id == "ts-scrambled"),
                    "{what}"
                );
                // Comportement d'avant : l'image n'a pas d'entrée à elle.
                assert_eq!(got.len(), map.len() - 1, "{what}");
            }
        }
    }
}

/// Le début d'un des deux champs d'une image, ou des deux, est perdu : toujours une entrée par image,
/// que la structure du flux soit déjà connue ou non. Un champ P lu seul ne dit pas le type de l'image
/// (I et P vont par paire).
#[covers("LOST.PIC.01")]
#[test]
fn field_start_lost_adds_no_picture() {
    let ts = split_heads(&paired_fields(30), VIDEO_PID);
    let map = picture_map(&ts, VIDEO_PID);
    // Paquet qui suit l'en-tête PES de chaque champ de l'image `k`.
    let heads = |k: usize| {
        let p = &map[k].packets;
        let second = (1..p.len())
            .find(|&i| ts[p[i] as usize * 188 + 1] & 0x40 != 0)
            .unwrap();
        [p[1], p[second + 1]]
    };
    for k in [0, 1, 13, 24, 29] {
        let [first, second] = heads(k);
        let own = if k % 12 == 0 {
            PictureType::I
        } else {
            PictureType::P
        };
        for (field, gone, kind) in [
            ("1er champ", vec![first], PictureType::Unknown),
            ("2e champ", vec![second], own),
            ("deux champs", vec![first, second], PictureType::Unknown),
        ] {
            let what = format!("image {k}, {field}");
            let (_, got, sink) = indexed(amputated(&ts, &gone));
            assert_all_there(&got, &map, &what);
            assert!(got.iter().all(|g| g.au.fields == 2), "{what}");
            let g = &got[k];
            let integrity = if gone.len() == 2 {
                Integrity::StartLost(LostStart {
                    why: LostWhy::SliceStart,
                    count: LostCount::One,
                    packets: Some(2),
                })
            } else {
                Integrity::Damaged
            };
            assert_eq!(
                (g.au.integrity, g.entry.picture),
                (integrity, kind),
                "{what}"
            );
            assert_eq!(got.iter().filter(|g| g.au.damaged).count(), 1, "{what}");
            assert_eq!(reports(&sink).len(), gone.len() - 1, "{what}");
        }
    }
    // Images de suite, structure inconnue puis connue.
    for (what, gone) in [
        ("0 et 1", [heads(0), heads(1)].concat()),
        (
            "0 et le 1er champ de 1",
            vec![heads(0)[0], heads(0)[1], heads(1)[0]],
        ),
        ("13 et 14", [heads(13), heads(14)].concat()),
        (
            "2e champ de 13 et 1er de 14",
            vec![heads(13)[1], heads(14)[0]],
        ),
    ] {
        let (_, got, _) = indexed(amputated(&ts, &gone));
        assert_all_there(&got, &map, what);
        assert!(got.iter().all(|g| g.au.fields == 2), "{what}");
    }
}

/// Deux images de suite au début perdu, codées en images entières : deux entrées, jamais une paire.
#[covers("LOST.PIC.01")]
#[test]
fn consecutive_frames_are_not_fields() {
    for name in ONE_PES_EACH {
        let ts = split_heads(&load(name), VIDEO_PID);
        let map = picture_map(&ts, VIDEO_PID);
        for ks in [vec![0, 1], vec![0, 1, 2], vec![20, 21]] {
            let gone: Vec<u64> = ks
                .iter()
                .flat_map(|&k| {
                    let p = &map[k];
                    let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
                    p.packets[1..=slice].to_vec()
                })
                .collect();
            let what = format!("{name}, images {ks:?}");
            let (_, got, _) = indexed(drop_packets(&ts, &gone));
            assert_all_there(&got, &map, &what);
            assert_eq!(lost(&got), ks, "{what}");
        }
    }
}

/// Rôle de référence de chaque entrée, contre la carte naïve (images I, P et B).
#[covers("LOST.PIC.01")]
#[test]
fn reference_is_the_one_of_the_slices() {
    for name in ["h264_720p_closed", "hevc_720p_main10", "mpeg2_576i_closed"] {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        let (_, got, _) = indexed(ts);
        assert_all_there(&got, &map, name);
        for kind in ['I', 'P', 'B'] {
            assert!(map.iter().any(|m| m.kind == kind), "{name} : {kind}");
        }
        assert!(map.iter().any(|m| m.reference) && map.iter().any(|m| !m.reference));
        for (g, m) in got.iter().zip(&map) {
            assert_eq!(g.au.reference, m.reference, "{name}, image {}", m.decode);
        }
    }
}

/// Sans perte, les débuts de PES signalés au découpeur ne changent rien, et rien n'est « perdu ».
#[covers("LOST.PIC.01")]
#[test]
fn healthy_framing_unchanged() {
    for name in BASES {
        let source = load(name);
        for ts in [split_heads(&source, VIDEO_PID), source] {
            let map = picture_map(&ts, VIDEO_PID);
            let (idx, got, sink) = indexed(ts.clone());
            assert_eq!(got.len(), map.len(), "{name}");
            assert!(
                got.iter().all(|g| g.au.integrity == Integrity::Whole),
                "{name}"
            );
            assert!(reports(&sink).is_empty(), "{name}");

            let codec: Codec = idx.with_video(VIDEO_PID, ma_ts::VideoIndex::codec).unwrap();
            let (mut told, mut plain) = (framer(codec), framer(codec));
            let (mut a, mut b) = (Vec::new(), Vec::new());
            let mut asm = PesAssembler::new(VIDEO_PID);
            let src = MemSource::new(ts);
            let mut scanner = PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
            let mut sink = VecSink::default();
            while let Some(ev) = scanner.next_event(&mut VecSink::default()).unwrap() {
                let ScanEvent::Packet(p) = ev else {
                    panic!("{name} : {ev:?}")
                };
                let Some(c) = asm.push(&p, &mut sink) else {
                    continue;
                };
                assert!(!c.gap_before && !c.scrambled && c.lost_packets.is_none());
                if c.pes_start.is_some() {
                    told.pes_start();
                }
                told.push(c.data, &mut a);
                plain.push(c.data, &mut b);
            }
            told.finish(&mut a);
            plain.finish(&mut b);
            assert!(a == b, "{name}");
            assert!(a.iter().all(|x| x.start_read), "{name}");
        }
    }
}

// ------------------------------------------------------------ images perdues au milieu du flux

const MISSING: &str = "ts-picture-missing";

/// Messages d'images perdues : (identifiant, image, paramètres après le PID).
fn missing_reports(sink: &VecSink) -> Vec<(&'static str, Option<u32>, (&'static str, Param))> {
    sink.messages
        .iter()
        .filter(|m| m.id.starts_with(MISSING))
        .map(|m| {
            assert_eq!(
                (m.severity, m.family, m.pid),
                (Severity::Warning, Family::Video, Some(VIDEO_PID))
            );
            assert!(m.offset.is_some());
            assert_eq!(m.params[0], ("pid", Param::Pid(VIDEO_PID)));
            assert_eq!(m.params.len(), 2);
            (m.id, m.decode_idx, m.params[1].clone())
        })
        .collect()
}

/// Les images `gone` (de suite) sont perdues, et elles seules : une entrée chacune, aux instants
/// qu'elles avaient à elles toutes ; numéros et horodatages des autres inchangés.
fn assert_missing(got: &[Got], sink: &VecSink, map: &[SourcePicture], gone: &[usize], what: &str) {
    assert_eq!(got.len(), map.len(), "{what} : nombre d'images");
    assert_eq!(lost(got), gone, "{what}");
    for (g, s) in got.iter().zip(map) {
        if !gone.contains(&(s.decode as usize)) {
            assert_eq!(
                (g.entry.pres_idx, g.au.pts_raw, g.au.dts, g.au.pts_source),
                (s.pres, s.pts, Some(s.dts), StampSource::Read),
                "{what} : image {}",
                s.decode
            );
        }
    }
    let mut stamps: Vec<i64> = gone.iter().map(|&k| map[k].pts).collect();
    stamps.sort_unstable();
    for (&k, pts) in gone.iter().zip(stamps) {
        let g = &got[k];
        assert_eq!(
            (g.au.pts_source, g.au.pts_raw, g.au.dts, g.au.dts_estimated),
            (StampSource::Estimated, pts, None, Some(map[k].dts)),
            "{what} : image {k}"
        );
        assert_eq!(
            (g.entry.picture, g.entry.rap, g.entry.leading),
            (PictureType::Unknown, RapKind::None, Leading::None),
            "{what}"
        );
        assert!(g.au.damaged && g.au.reference && g.au.depends_on.is_none());
        assert_eq!(g.start_lost().unwrap().count, LostCount::One, "{what}");
    }
    assert_eq!(
        missing_reports(sink),
        [(
            MISSING,
            Some(gone[0] as u32),
            ("count", Param::UInt(gone.len() as u64))
        )],
        "{what}"
    );
}

/// Une seule entrée ajoutée, après l'image `k`, au PTS inconnu : `count`, message `id`.
fn assert_one_case(got: &[Got], sink: &VecSink, k: usize, count: LostCount, what: &str) {
    assert_eq!(lost(got), [k + 1], "{what}");
    let g = &got[k + 1];
    assert_eq!(g.start_lost().unwrap().count, count, "{what}");
    assert_eq!(g.au.pts_source, StampSource::Unknown, "{what}");
    assert!(g.au.pts_estimated && g.au.dts.is_none() && g.au.dts_estimated.is_none());
    // Montrée juste après la dernière image lue avant la perte.
    let before = got[..=k].iter().map(|g| g.entry.pres_idx).max().unwrap();
    assert_eq!(g.entry.pres_idx, before + 1, "{what}");
    let r = missing_reports(sink);
    assert_eq!(r.len(), 1, "{what}");
    assert_eq!(r[0].1, Some(k as u32 + 1), "{what}");
}

#[covers("LOST.PIC.01", "LOST.PIC.03")]
#[test]
fn pusi_lost_one_picture() {
    for name in ONE_PES_EACH {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        let mut tried = 0;
        for k in chosen(&map)
            .into_iter()
            .filter(|&k| k > 0 && k + 1 < map.len())
        {
            let p = &map[k];
            for n in [1, 3] {
                if n >= p.packets.len() {
                    continue;
                }
                let what = format!("{name}, image {k} ({}), {n} paquets", p.kind);
                let cut = amputated(&ts, &p.packets[..n]);
                let (idx, got, sink) = indexed(cut.clone());
                if !p.packets[..n].contains(&p.first_slice) {
                    // Début de tranche reçu : l'image est lue, au PTS déduit.
                    assert_eq!(got.len(), map.len(), "{what}");
                    assert!(lost(&got).is_empty(), "{what}");
                    for (g, s) in got.iter().zip(&map) {
                        assert_eq!((g.entry.pres_idx, g.au.pts_raw), (s.pres, s.pts), "{what}");
                    }
                    assert_eq!(got[k].au.pts_source, StampSource::Estimated, "{what}");
                    continue;
                }
                tried += 1;
                assert_missing(&got, &sink, &map, &[k], &what);
                let l = got[k].start_lost().unwrap();
                assert_eq!((l.why, l.packets), (LostWhy::PesStart, Some(n as u8)));
                let damaged: Vec<usize> = (0..got.len()).filter(|&i| got[i].au.damaged).collect();
                assert_eq!(damaged, [k - 1, k], "{what}");
                // Ses octets : ce qui en est reçu ; ceux de l'image d'avant sont les siens.
                let g = &got[k].au;
                let left = ((p.packets.len() - n) * 184) as u32;
                assert!(
                    g.size > 0 && g.size <= left && g.size + 184 > left,
                    "{what}"
                );
                assert_eq!(g.start.packet_offset, p.packets[0] * 188, "{what}");
                let (_, whole, _) = indexed(ts.clone());
                assert_eq!(got[k - 1].au.size, whole[k - 1].au.size, "{what}");
                assert_eq!(got[k - 1].entry.rap, whole[k - 1].entry.rap, "{what}");
                let (mut buf, mut es) = (Vec::new(), EsMap::default());
                idx.read_entry(&MemSource::new(cut), VIDEO_PID, g, &mut buf, &mut es)
                    .unwrap();
                assert_eq!(buf.len(), g.size as usize, "{what}");
                assert_eq!(es.loss_packet(), Some(p.packets[0]), "{what}");
            }
        }
        assert!(tried > 0, "{name}");
    }
}

#[covers("LOST.PIC.03")]
#[test]
fn whole_pictures_lost() {
    for name in ONE_PES_EACH {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        let mut tried = BTreeSet::new();
        let mut firsts = chosen(&map);
        // Une image I et les images B qui la suivent.
        firsts.extend(
            (map.len() / 3..map.len() - 3).find(|&i| {
                map[i].kind == 'I' && (map[i + 1].kind == 'B' || map[i + 1].kind == 'P')
            }),
        );
        // Perte juste après le début du flux : la cadence se lit après elle.
        firsts.push(1);
        for first in firsts {
            for n in 1..=3 {
                if first == 0 || first + n >= map.len() {
                    continue;
                }
                let gone: Vec<usize> = (first..first + n).collect();
                let packets: Vec<u64> = gone.iter().flat_map(|&k| map[k].packets.clone()).collect();
                if packets.len().is_multiple_of(16) {
                    continue;
                }
                tried.insert(n);
                let what = format!("{name}, images {gone:?}");
                let (idx, got, sink) = indexed(amputated(&ts, &packets));
                assert_missing(&got, &sink, &map, &gone, &what);
                for &k in &gone {
                    let l = got[k].start_lost().unwrap();
                    assert_eq!((l.why, got[k].au.size), (LostWhy::Nothing, 0), "{what}");
                }
                // La position rend l'image qui a des octets.
                let at = got[first].au.start.packet_offset;
                let after = map[first + n].packets[0] - packets.len() as u64;
                assert_eq!(at, after * 188, "{what}");
                let found = idx
                    .frame_of(ma_store::ReadLane::Query, VIDEO_PID, at, true)
                    .unwrap();
                assert_eq!(
                    found,
                    ma_ts::FrameLookup::Frame((first + n) as u32),
                    "{what}"
                );
            }
        }
        assert_eq!(tried.len(), 3, "{name}");
    }
}

/// Fin d'une image, une image entière et début d'une autre : la perte n'en compte qu'une, et le reste
/// de la dernière lui revient.
#[covers("LOST.PIC.03")]
#[test]
fn loss_across_pictures() {
    for name in ONE_PES_EACH {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        let k = (20..map.len() - 2)
            .find(|&k| {
                let (a, b) = (&map[k - 1].packets, &map[k + 1].packets);
                a.len() > 1
                    && b.len() > 1
                    && !(2 + map[k].packets.len()).is_multiple_of(16)
                    && map[k + 1].first_slice == b[0]
            })
            .unwrap();
        let gone: Vec<u64> = std::iter::once(*map[k - 1].packets.last().unwrap())
            .chain(map[k].packets.iter().copied())
            .chain([map[k + 1].packets[0]])
            .collect();
        let (_, got, sink) = indexed(amputated(&ts, &gone));
        assert_missing(&got, &sink, &map, &[k, k + 1], name);
        let why = |k: usize| got[k].start_lost().unwrap().why;
        assert_eq!((why(k), why(k + 1)), (LostWhy::Nothing, LostWhy::PesStart));
    }
}

#[covers("LOST.PIC.03")]
#[test]
fn loss_inside_a_picture_adds_nothing() {
    for name in ONE_PES_EACH {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        for k in chosen(&map) {
            let p = &map[k].packets;
            // Milieu, puis dernier paquet : la perte touche alors l'image d'après.
            for gone in [p.len() / 2, p.len() - 1] {
                if gone == 0 || p[gone] <= map[k].first_slice || k + 1 == map.len() {
                    continue;
                }
                let what = format!("{name}, image {k}, paquet {gone}");
                let (_, got, sink) = indexed(amputated(&ts, &[p[gone]]));
                assert_all_there(&got, &map, &what);
                assert!(
                    lost(&got).is_empty() && missing_reports(&sink).is_empty(),
                    "{what}"
                );
                assert_eq!(got[k].au.integrity, Integrity::Damaged, "{what}");
            }
        }
    }
}

/// Paquets des images `first..first + n`, au moins `n` tel que l'essai se voie au compteur.
fn run_of(map: &[SourcePicture], first: usize, n: usize) -> (usize, Vec<u64>) {
    (n..map.len() - first)
        .map(|n| {
            let run = map[first..first + n].iter();
            (n, run.flat_map(|m| m.packets.clone()).collect::<Vec<_>>())
        })
        .find(|(_, p)| !p.len().is_multiple_of(16))
        .unwrap()
}

/// `ts` répété `n` fois, horodatages et compteurs à la suite : un flux plus long que ceux du corpus.
fn repeated(ts: &[u8], n: u64, length: u64) -> Vec<u8> {
    let count = |pid: u16| {
        let own = ts.chunks(188).filter(|p| common::pid_of(p) == pid);
        own.filter(|p| p[3] & 0x10 != 0).count() as u64
    };
    let pids: BTreeSet<u16> = ts.chunks(188).map(common::pid_of).collect();
    let counts: Vec<(u16, u64)> = pids.into_iter().map(|p| (p, count(p))).collect();
    (0..n)
        .flat_map(|i| {
            let mut copy = ts.to_vec();
            common::shift_pes_pts(&mut copy, VIDEO_PID, i * length);
            common::shift_pcr(&mut copy, i * length);
            for p in copy.as_chunks_mut::<188>().0 {
                let pid = common::pid_of(p);
                let c = counts.iter().find(|c| c.0 == pid).unwrap().1;
                p[3] = (p[3] & 0xF0) | ((u64::from(p[3] & 15) + i * c) & 15) as u8;
            }
            copy
        })
        .collect()
}

#[covers("LOST.PIC.03")]
#[test]
fn long_loss_gives_one_case() {
    let one = load("h264_720p_nob");
    let length = picture_map(&one, VIDEO_PID).len() as u64 * 3600;
    let ts = repeated(&one, (15 * 90_000 / length) + 1, length);
    let map = picture_map(&ts, VIDEO_PID);
    // 11 s à 25 i/s.
    let (n, gone) = run_of(&map, 30, 275);
    let (_, got, sink) = indexed(amputated(&ts, &gone));
    assert_one_case(&got, &sink, 29, LostCount::About(n as u32), "11 s");
    assert_eq!(
        missing_reports(&sink)[0],
        (
            "ts-picture-missing-about",
            Some(30),
            ("count", Param::UInt(n as u64))
        )
    );
    assert_eq!(got.len(), map.len() - n + 1);
    // Juste au-dessous de 10 s : une entrée par image.
    let (n, gone) = run_of(&map, 30, 240);
    assert!(n < 249);
    let (_, got, sink) = indexed(amputated(&ts, &gone));
    let lost: Vec<usize> = (30..30 + n).collect();
    assert_missing(&got, &sink, &map, &lost, "240 images");
}

fn clock_break(sink: &VecSink) {
    let r = missing_reports(sink);
    assert_eq!(r[0].0, "ts-picture-missing-unknown");
    assert_eq!(r[0].2, ("why", Param::Text("clock_break".into())));
}

/// Position du 1er paquet de `data` qui porte un PCR.
fn first_pcr(data: &[u8]) -> usize {
    let mut packets = data.chunks(188);
    let own = |p: &[u8]| p[3] & 0x20 != 0 && p[4] >= 7 && p[5] & 0x10 != 0;
    packets.position(own).unwrap() * 188
}

/// Perte à l'endroit d'un changement d'horloge, annoncé ou non.
#[covers("LOST.PIC.03")]
#[test]
fn clock_break_gives_one_case() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let access = (40..map.len()).find(|&i| map[i].kind == 'I').unwrap();
    let at = map[access].packets[0] as usize * 188;
    for back in [false, true] {
        let mut second = ts[at..].to_vec();
        // Recul de 20 s, ou avance de 5 s annoncée par le PCR.
        let shift = if back {
            (1u64 << 33) - 20 * 90_000
        } else {
            5 * 90_000
        };
        common::shift_pes_pts(&mut second, VIDEO_PID, shift);
        common::shift_pcr(&mut second, shift);
        if !back {
            let pcr = first_pcr(&second);
            second[pcr + 5] |= 0x80;
            // Le PCR annoncé est au plus tard dans le 1er paquet de l'image d'accès.
            assert!(pcr as u64 <= 188 * 4, "PCR trop loin : {pcr}");
        }
        let joined = [&ts[..at], &second].concat();
        // Les 2 images d'avant la rupture.
        // Sauf leur dernier paquet, où la perte se voit : le compteur peut sauter à la rupture annoncée.
        let (n, mut gone) = run_of(&map, access - 2, 2);
        assert_eq!(n, 2);
        gone.pop();
        let (_, got, sink) = indexed(amputated(&joined, &gone));
        let what = format!("recul : {back}");
        let count = LostCount::Unknown(CountDoubt::ClockBreak);
        assert_one_case(&got, &sink, access - 3, count, &what);
        clock_break(&sink);
        assert_eq!(got.len(), map.len() - 1, "{what}");
        // Sans perte, la rupture seule ne fait pas de case.
        let (_, got, sink) = indexed(joined);
        assert_eq!(got.len(), map.len(), "{what}");
        assert!(lost(&got).is_empty() && missing_reports(&sink).is_empty());
    }
}

/// Jonction d'un segment absent, déclaré tel ou perdu à la lecture : la ligne du segment dit déjà ce qui
/// manque, donc ni case ni message, comme à une discontinuité seulement déclarée.
#[covers("LOST.PIC.03", "SEG.MISSING.01")]
#[test]
fn absent_segment_adds_nothing() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let starts: Vec<usize> = (1..map.len()).filter(|&i| map[i].kind == 'I').collect();
    let (a, b) = (starts[0], starts[1]);
    let at = |k: usize| map[k].packets[0] as usize * 188;
    let left = map.len() - (b - a);
    // Même horloge de part et d'autre, ou nouvelle horloge annoncée par le PCR.
    for announced in [false, true] {
        let mut second = moved(&ts[at(b)..], if announced { 5 * 90_000 } else { 0 }, 3);
        if announced {
            let pcr = first_pcr(&second);
            second[pcr + 5] |= 0x80;
        }
        for away in [true, false] {
            let index = |first: &[u8]| {
                let junction = [first.len() as u64];
                let absent: &[u64] = if away { &junction } else { &[] };
                let opts = IndexOptions {
                    discontinuities: ma_core::Discontinuities::with_lost(junction.to_vec(), absent),
                    ..IndexOptions::default()
                };
                indexed_with([first, &second].concat(), &opts)
            };
            let what = format!("absent : {away}, horloge annoncée : {announced}");
            let first = &ts[..at(a)];
            let (got, sink) = index(first);
            assert_eq!(got.len(), left, "{what}");
            assert!(lost(&got).is_empty(), "{what}");
            assert!(missing_reports(&sink).is_empty(), "{what}");
            assert!(got.iter().all(|g| !g.au.damaged), "{what}");
            if !away {
                continue;
            }
            // Perte dans la dernière image d'avant : elle est abîmée, et l'écart qui passe par le segment
            // absent ne prouve pas qu'une autre manque.
            let last = &map[a - 1].packets;
            let (got, sink) = index(&amputated(first, &last[last.len() / 2..][..1]));
            assert_eq!(got.len(), left, "{what}");
            assert!(lost(&got).is_empty(), "{what}");
            assert!(missing_reports(&sink).is_empty(), "{what}");
            assert!(got[a - 1].au.damaged, "{what}");
            // Image perdue dans le segment d'avant : sa case y est.
            let gone = a - 8;
            let (got, sink) = index(&amputated(first, &map[gone].packets));
            assert_eq!(got.len(), left, "{what}");
            assert_eq!(lost(&got), [gone], "{what}");
            assert_eq!(missing_reports(&sink).len(), 1, "{what}");
        }
    }
}

/// Les références restées dans un segment absent manquent aux images d'après, jusqu'au point d'accès suivant :
/// elles le disent, sans case ni message.
#[covers("LOST.UI.02", "SEG.MISSING.01")]
#[test]
fn an_absent_segment_is_a_cause() {
    for (name, heads) in [
        ("h264_720p_nob", false),
        ("h264_720p_recovery", true),
        ("hevc_720p_open_gop", true),
    ] {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        let access: Vec<usize> = (1..map.len()).filter(|&i| map[i].kind == 'I').collect();
        let from = access[0];
        let leads = |a: usize| map[a + 1..].iter().any(|p| p.pres < map[a].pres);
        let j = (1..access.len() - 1)
            .find(|&j| leads(access[j]) == heads)
            .unwrap();
        // Le segment d'après commence sur un point d'accès, puis au milieu d'un GOP.
        for to in [access[j], access[j] + 7] {
            for away in [true, false] {
                let what = format!("{name}, reprise en {to}, absent : {away}");
                let at = |k: usize| map[k].packets[0] as usize * 188;
                let junction = [at(from) as u64];
                let absent: &[u64] = if away { &junction } else { &[] };
                let opts = IndexOptions {
                    discontinuities: ma_core::Discontinuities::with_lost(junction.to_vec(), absent),
                    ..IndexOptions::default()
                };
                let bytes = [&ts[..at(from)], &moved(&ts[at(to)..], 0, 3)].concat();
                let (got, sink) = indexed_with(bytes, &opts);
                assert_eq!(got.len(), map.len() - (to - from), "{what}");
                assert!(lost(&got).is_empty(), "{what}");
                assert!(missing_reports(&sink).is_empty(), "{what}");
                // Premier point d'accès d'après la jonction ; ses images de tête se présentent avant lui.
                let next = if to == access[j] { to } else { access[j + 1] };
                let mut marked = 0;
                for (i, g) in got.iter().enumerate() {
                    let k = if i < from { i } else { i + to - from };
                    let needs =
                        away && k >= to && k != next && (k < next || map[k].pres < map[next].pres);
                    let want = needs.then_some(DependsOn::AbsentSegment);
                    assert_eq!(g.au.depends_on, want, "{what}, image {k}");
                    marked += usize::from(needs);
                }
                assert_eq!(marked > 0, away && (heads || to != next), "{what}");
            }
        }
    }
}

/// `ts` sans une de ses images, compteurs de la vidéo recalés : un trou de cadence, sans perte. Rend
/// aussi le rang de l'image.
fn quiet_hole(ts: &[u8], map: &[SourcePicture]) -> (Vec<u8>, usize) {
    let k = (30..map.len()).find(|&i| map[i].kind != 'I').unwrap();
    let gone = &map[k].packets;
    let mut cut = drop_packets(ts, gone);
    assert_eq!(cut.len(), ts.len() - gone.len() * 188);
    let from = gone[0] as usize * 188;
    for p in cut[from..].as_chunks_mut::<188>().0 {
        if common::pid_of(p) == VIDEO_PID {
            p[3] = (p[3] & 0xF0) | (p[3].wrapping_sub(gone.len() as u8) & 15);
        }
    }
    (cut, k)
}

#[covers("LOST.PIC.03")]
#[test]
fn cut_without_loss_creates_nothing() {
    for name in ONE_PES_EACH {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        let (cut, _) = quiet_hole(&ts, &map);
        let (_, got, sink) = indexed(cut);
        assert_eq!(got.len(), map.len() - 1, "{name}");
        assert!(
            lost(&got).is_empty() && missing_reports(&sink).is_empty(),
            "{name}"
        );
        assert!(got.iter().all(|g| !g.au.damaged), "{name}");
    }
}

/// Paquet d'un autre PID perdu à côté du trou de cadence.
#[covers("LOST.PIC.03")]
#[test]
fn loss_on_another_pid_creates_nothing() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let (cut, k) = quiet_hole(&ts, &map);
    // Audio fabriqué, dont le compteur saute à l'endroit du trou.
    let at = map[k].packets[0] as usize * 188;
    let other = |cc: u8| ma_ts::testutil::packet(0x1ABC, false, cc, None, &[7; 184]);
    let bytes = [&cut[..at], &other(3), &other(9), &cut[at..]].concat();
    let (idx, got, sink) = indexed(bytes);
    assert!(idx.losses().iter().any(|l| l.pid == Some(0x1ABC)));
    assert_eq!(got.len(), map.len() - 1);
    assert!(lost(&got).is_empty() && missing_reports(&sink).is_empty());
}

#[covers("LOST.PIC.03", "LOST.MSG.01")]
#[test]
fn scrambled_run_creates_nothing() {
    for name in ONE_PES_EACH {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        for n in 1..=3 {
            let run: Vec<u64> = map[30..30 + n]
                .iter()
                .flat_map(|m| m.packets.clone())
                .collect();
            let mut cut = ts.clone();
            scramble(&mut cut, &run);
            assert_ne!(cut, ts);
            let (_, got, sink) = indexed(cut);
            assert_eq!(got.len(), map.len() - n, "{name}, {n} images");
            assert!(lost(&got).is_empty() && missing_reports(&sink).is_empty());
        }
    }
}

/// Synchronisation perdue sur 16 paquets de la vidéo : invisible à son compteur, pas au flux.
#[covers("LOST.PIC.03")]
#[test]
fn sync_loss_shows_what_the_counter_hides() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let (k, n) = (20..map.len() - 9)
        .flat_map(|k| (1..8).map(move |n| (k, n)))
        .find(|&(k, n)| {
            let run = &map[k..k + n];
            run.iter()
                .map(|m| m.packets.len())
                .sum::<usize>()
                .is_multiple_of(16)
        })
        .unwrap();
    let gone: Vec<u64> = map[k..k + n]
        .iter()
        .flat_map(|m| m.packets.clone())
        .collect();
    let cut = drop_packets(&ts, &gone);
    assert_eq!(cut.len(), ts.len() - gone.len() * 188);
    // Sans autre signe, rien ne la montre.
    let (_, got, _) = indexed(cut.clone());
    assert_eq!(got.len(), map.len() - n);
    // Octets parasites, hors de la grille des paquets.
    let at = gone[0] as usize * 188;
    let bytes = [&cut[..at], &[0x11; 50], &cut[at..]].concat();
    let (_, got, sink) = indexed(bytes);
    let lost: Vec<usize> = (k..k + n).collect();
    assert_missing(&got, &sink, &map, &lost, "synchronisation");
    assert!(got[k - 1].au.damaged);
}

/// Un champ perdu, ou les deux champs voisins de deux images : aucune image de plus, aucun numéro
/// décalé ; les images touchées sont abîmées. Des images entières : une entrée chacune.
#[covers("LOST.PIC.03")]
#[test]
fn one_lost_field_adds_no_picture() {
    let ts = paired_fields(40);
    let map = picture_map(&ts, VIDEO_PID);
    let fields = |k: usize| {
        let p = &map[k].packets;
        let second = (1..p.len())
            .find(|&i| ts[p[i] as usize * 188 + 1] & 0x40 != 0)
            .unwrap();
        [p[..second].to_vec(), p[second..].to_vec()]
    };
    for k in [10, 12, 13, 23] {
        let ([a, b], [c, d]) = (fields(k), fields(k + 1));
        for (what, gone, hit) in [
            ("1er champ", a.clone(), vec![k]),
            ("début du 1er champ", a[..1].to_vec(), vec![k]),
            ("2e champ", b.clone(), vec![k]),
            ("début du 2e champ", b[..1].to_vec(), vec![k]),
            (
                "2e champ et le 1er suivant",
                [&b[..], &c].concat(),
                vec![k, k + 1],
            ),
        ] {
            let what = format!("image {k}, {what}");
            let (_, got, sink) = indexed(amputated(&ts, &gone));
            assert_eq!(got.len(), map.len(), "{what}");
            assert!(
                lost(&got).is_empty() && missing_reports(&sink).is_empty(),
                "{what}"
            );
            for (g, s) in got.iter().zip(&map) {
                assert_eq!(g.entry.pres_idx, s.pres, "{what}");
                let own = hit.contains(&(s.decode as usize));
                assert_eq!(g.au.fields, if own { 1 } else { 2 }, "{what}, {}", s.decode);
                if own {
                    assert!(g.au.damaged, "{what}");
                } else {
                    assert_eq!(g.au.pts_raw, s.pts, "{what}");
                }
            }
            // Seul lu, un 2e champ P ne dit pas le type de l'image.
            if what.contains("1er champ") && !what.contains("2e") {
                assert_eq!(got[k].entry.picture, PictureType::Unknown, "{what}");
            }
        }
        for (what, gone, hit) in [
            ("image", [&a[..], &b].concat(), vec![k]),
            ("deux images", [&a[..], &b, &c, &d].concat(), vec![k, k + 1]),
        ] {
            let what = format!("{k}, {what}");
            if gone.len().is_multiple_of(16) {
                continue;
            }
            let (_, got, sink) = indexed(amputated(&ts, &gone));
            assert_missing(&got, &sink, &map, &hit, &what);
            assert!(got.iter().all(|g| g.au.fields == 2), "{what}");
        }
        // Une image et le 1er champ de la suivante.
        let gone = [&a[..], &b, &c].concat();
        let (_, got, _) = indexed(amputated(&ts, &gone));
        assert_eq!((got.len(), lost(&got)), (map.len(), vec![k]), "{k}");
        assert_eq!(got[k].au.pts_raw, map[k].pts);
        assert_eq!((got[k + 1].au.fields, got[k + 2].au.fields), (1, 2));
    }
}

#[covers("LOST.PIC.03")]
#[test]
fn loss_at_the_wrap() {
    let ts = load("h264_720p_pts_wrap");
    let map = picture_map(&ts, VIDEO_PID);
    let wrap = (1..map.len()).find(|&i| map[i].dts >= 1 << 33).unwrap();
    let mut tried = 0;
    for first in wrap - 4..wrap + 3 {
        for n in 1..=3 {
            let gone: Vec<usize> = (first..first + n).collect();
            let packets: Vec<u64> = gone.iter().flat_map(|&k| map[k].packets.clone()).collect();
            if packets.len().is_multiple_of(16) {
                continue;
            }
            tried += 1;
            let (_, got, sink) = indexed(amputated(&ts, &packets));
            assert_missing(&got, &sink, &map, &gone, &format!("images {gone:?}"));
        }
    }
    assert!(tried > 10);
}

/// Deux pertes entre deux images datées (PES groupés) : on ne sait pas de quel côté manque l'image.
#[covers("LOST.PIC.03")]
#[test]
fn several_losses_are_not_counted() {
    let ts = load("h264_720p_pes_grouped");
    let map = picture_map(&ts, VIDEO_PID);
    let opens = |k: usize| ts[map[k].packets[0] as usize * 188 + 1] & 0x40 != 0;
    // Les paquets d'un PES, dont ceux que ses deux images partagent.
    let whole = |k: usize| -> Vec<u64> {
        let own = map[k].packets[0]..map[k + 2].packets[0];
        own.filter(|&n| common::pid_of(&ts[n as usize * 188..]) == VIDEO_PID)
            .collect()
    };
    // Perte au milieu d'une image datée ; la suivante, du même PES, est reçue ; puis un PES perdu.
    let k = (30..map.len() - 6)
        .find(|&k| {
            opens(k) && opens(k + 2) && opens(k + 4) && (1..15).contains(&(whole(k + 2).len() % 16))
        })
        .unwrap();
    let whole = whole(k + 2);
    let middle = map[k].packets[map[k].packets.len() / 2];
    let gone = [&[middle], &whole[..]].concat();
    let (_, got, sink) = indexed(amputated(&ts, &gone));
    let count = LostCount::Unknown(CountDoubt::SeveralLosses);
    assert_one_case(&got, &sink, k, count, "deux pertes");
    assert_eq!(
        missing_reports(&sink)[0].2,
        ("why", Param::Text("several_losses".into()))
    );
    // Une seule perte : les deux images du PES, au bon rang, aux instants inconnus.
    let (_, got, _) = indexed(amputated(&ts, &whole));
    assert_eq!((got.len(), lost(&got)), (map.len(), vec![k + 2, k + 3]));
}

/// Une perte tous les deux paquets, sur des images d'un paquet espacées de 300 ticks : le nombre
/// d'entrées ajoutées reste borné.
#[covers("LOST.PIC.03")]
#[test]
fn hostile_losses_are_bounded() {
    let (ts, losses) = hostile_stream(40_000);
    let (_, got, _) = indexed(ts);
    let read = got.iter().filter(|g| g.start_lost().is_none()).count();
    let added = got.len() - read;
    assert!(read > 30_000, "{read}");
    assert!(added > losses, "{added} entrées pour {losses} pertes");
    assert!(
        added <= ma_ts::MAX_LOST_PICTURES as usize + losses,
        "{added}"
    );
}

/// `n` images MPEG-2 d'un paquet, une perte toutes les deux images, qui en fait manquer deux de plus.
fn hostile_stream(n: u64) -> (Vec<u8>, usize) {
    use ma_ts::testutil::{packet, pat, pes_bytes, pmt, psi_packets};
    // En-tête d'image P, puis une tranche.
    let picture = [
        0, 0, 1, 0, 0, 0x17, 0xFF, 0xFB, 0x80, 0, 0, 1, 1, 0x2B, 0x7E, 0x7F,
    ];
    let mut out = psi_packets(0, &pat(1, 0, &[(1, common::PMT_PID)]), 0).concat();
    let streams: &[(u8, u16, &[u8])] = &[(0x02, VIDEO_PID, &[])];
    out.extend(psi_packets(common::PMT_PID, &pmt(1, 0, VIDEO_PID, &[], streams), 0).concat());
    let (mut cc, mut pts, mut losses) = (0u8, 90_000u64, 0);
    for i in 0..n {
        out.extend(packet(
            VIDEO_PID,
            true,
            cc & 15,
            None,
            &pes_bytes(Some(pts), None, &picture),
        ));
        (cc, pts) = (cc.wrapping_add(1), pts + 300);
        if i > 40 && i % 2 == 0 {
            (cc, pts, losses) = (cc.wrapping_add(2), pts + 600, losses + 1);
        }
    }
    (out, losses)
}

/// La porte rend les mêmes entrées, que l'index soit publié à chaque paquet ou seulement à la fin.
#[covers("LOST.PIC.03")]
#[test]
fn publish_period_changes_nothing() {
    let ts = load("h264_720p_closed");
    let map = picture_map(&ts, VIDEO_PID);
    let mut gone = run_of(&map, 20, 2).1;
    gone.extend([map[40].packets[0], map[43].packets[0]]);
    gone.extend(run_of(&map, 60, 3).1);
    let cut = drop_packets(&ts, &gone);
    assert_eq!(cut.len(), ts.len() - gone.len() * 188);
    let run = |every, chunk_size| {
        let opts = IndexOptions {
            publish_every: every,
            chunk_size,
            ..IndexOptions::default()
        };
        let (got, sink) = indexed_with(cut.clone(), &opts);
        let entries: Vec<String> = got
            .iter()
            .map(|g| format!("{:?} {:?}", g.entry, g.au))
            .collect();
        (entries, sink.messages)
    };
    let each = run(std::time::Duration::ZERO, 188);
    let last = run(std::time::Duration::from_secs(3600), 4 << 20);
    assert_eq!(each, last);
    assert!(each.1.iter().filter(|m| m.id == MISSING).count() >= 3);
}

/// Rang d'un paquet du milieu de chaque PES de l'image : ni son début, ni celui de sa tranche.
fn middles(ts: &[u8], p: &SourcePicture) -> Vec<u64> {
    let starts = |i: usize| ts[p.packets[i] as usize * 188 + 1] & 0x40 != 0;
    let at = (0..p.packets.len()).filter(|&i| starts(i));
    at.map(|i| p.packets[i + 2]).collect()
}

/// La cadence s'apprend encore après une perte : 50 i/s, une perte, 25 i/s, une perte.
#[covers("LOST.PIC.03")]
#[test]
fn rate_change_after_a_loss_adds_nothing() {
    let ts = coded_pictures((0..80).map(|i| (false, if i < 30 { 1800 } else { 3600 })));
    let map = picture_map(&ts, VIDEO_PID);
    assert_eq!(map.len(), 80);
    let first = middles(&ts, &map[10])[0];
    let (_, got, sink) = indexed(amputated(&ts, &[first, middles(&ts, &map[60])[0]]));
    assert_all_there(&got, &map, "pertes internes");
    assert!(lost(&got).is_empty() && missing_reports(&sink).is_empty());
    // Et une image perdue à la nouvelle cadence se compte.
    let gone = [&[first], &map[60].packets[..]].concat();
    let (_, got, sink) = indexed(amputated(&ts, &gone));
    assert_missing(&got, &sink, &map, &[60], "image à la nouvelle cadence");
}

/// Images codées en champs et en trames mêlées : une perte interne n'ajoute rien, une image perdue
/// compte pour une, quel que soit son genre et celui de ses voisines.
#[covers("LOST.PIC.03")]
#[test]
fn fields_and_frames_mixed() {
    // 10 images en champs, 8 trames, puis une image sur 3 en champs.
    let fields = |i: u32| i < 10 || (i >= 18 && i.is_multiple_of(3));
    let ts = coded_pictures((0..70).map(|i| (fields(i), 3600)));
    let map = picture_map(&ts, VIDEO_PID);
    assert_eq!(map.len(), 70);
    for k in 6..45 {
        for gone in middles(&ts, &map[k]) {
            let what = format!("image {k}, paquet {gone}");
            let (_, got, sink) = indexed(amputated(&ts, &[gone]));
            assert_all_there(&got, &map, &what);
            assert!(
                lost(&got).is_empty() && missing_reports(&sink).is_empty(),
                "{what}"
            );
        }
        let what = format!("image {k} perdue");
        let (_, got, sink) = indexed(amputated(&ts, &map[k].packets));
        assert_missing(&got, &sink, &map, &[k], &what);
    }
}

/// Des images embrouillées à côté d'une vraie perte ne sont pas comptées comme perdues.
#[covers("LOST.PIC.03")]
#[test]
fn scrambled_pictures_next_to_a_loss_are_not_counted() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let k = 30;
    let packets = |r: std::ops::Range<usize>| -> Vec<u64> {
        map[r].iter().flat_map(|m| m.packets.clone()).collect()
    };
    let p = &map[k].packets;
    let run = packets(k + 1..k + 4);
    for (what, gone) in [
        ("au milieu de l'image d'avant", vec![p[p.len() / 2]]),
        ("à la fin de l'image d'avant", vec![p[p.len() - 1]]),
        ("dans la suite embrouillée", vec![run[run.len() / 2]]),
        ("à la fin de la suite", vec![run[run.len() - 1]]),
        ("juste après la suite", vec![map[k + 4].packets[0]]),
        ("une image entière après la suite", run_of(&map, k + 4, 1).1),
    ] {
        let mut cut = ts.clone();
        scramble(&mut cut, &run);
        let (_, got, sink) = indexed(amputated(&cut, &gone));
        assert!(
            missing_reports(&sink).is_empty(),
            "{what} : {:?}",
            missing_reports(&sink)
        );
        assert!(lost(&got).is_empty(), "{what}");
        assert!(got.len() <= map.len() - 3, "{what}");
    }
    // Au-delà de l'écart embrouillé, le compte reprend.
    let mut cut = ts.clone();
    scramble(&mut cut, &run);
    let (_, got, sink) = indexed(amputated(&cut, &map[k + 8].packets));
    assert_eq!(lost(&got), [k + 8 - 3]);
    assert_eq!(missing_reports(&sink).len(), 1);
}

/// `second`, dont les horodatages avancent de `shift` et les compteurs de la vidéo de `counters`.
fn moved(second: &[u8], shift: u64, counters: u8) -> Vec<u8> {
    let mut second = second.to_vec();
    common::shift_pes_pts(&mut second, VIDEO_PID, shift);
    common::shift_pcr(&mut second, shift);
    for p in second.as_chunks_mut::<188>().0 {
        if common::pid_of(p) == VIDEO_PID {
            p[3] = (p[3] & 0xF0) | (p[3].wrapping_add(counters) & 15);
        }
    }
    second
}

/// Épissure conforme : un paquet sans charge du PID vidéo annonce la nouvelle horloge et la nouvelle
/// suite du compteur (H.222.0 §2.4.3.5).
#[covers("LOST.PIC.03")]
#[test]
fn announced_splice_without_payload_is_not_a_loss() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let access = (40..map.len()).find(|&i| map[i].kind == 'I').unwrap();
    let at = map[access].packets[0] as usize * 188;
    let second = moved(&ts[at..], 5 * 90_000, 5);
    // Champ d'adaptation seul : le PCR de la suite, `discontinuity_indicator`, compteur d'avant elle.
    let pcr = first_pcr(&second);
    assert_eq!(common::pid_of(&second[pcr..]), VIDEO_PID);
    let mut only = [0xFF; 188];
    only[..4].copy_from_slice(&[0x47, second[1] & 0x1F, second[2], 0]);
    only[3] = 0x20 | (second[3].wrapping_sub(1) & 15);
    only[4..6].copy_from_slice(&[183, 0x90]);
    only[6..12].copy_from_slice(&second[pcr + 6..pcr + 12]);
    let joined = [&ts[..at], &only, &second].concat();
    let (_, got, sink) = indexed(joined);
    let gaps = sink.messages.iter().filter(|m| m.id == "ts-cc-gap");
    assert_eq!(gaps.filter(|m| m.pid == Some(VIDEO_PID)).count(), 0);
    assert_eq!(got.len(), map.len());
    assert!(lost(&got).is_empty() && missing_reports(&sink).is_empty());
    assert!(got.iter().all(|g| !g.au.damaged));
}

/// À une limite reconstituée, la case reste, et son message porte la mention, comme `ts-cc-gap`.
#[covers("LOST.PIC.03", "HLS.RECON.06")]
#[test]
fn missing_at_a_reconstructed_boundary_is_marked() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let access = (40..map.len()).find(|&i| map[i].kind == 'I').unwrap();
    let at = map[access].packets[0] as usize * 188;
    // Recul (rupture d'horloge), 8 images d'avance (compte exact), 1 min d'avance (compte approché).
    for shift in [(1u64 << 33) - 20 * 90_000, 8 * 3600, 60 * 90_000] {
        let joined = [&ts[..at], &moved(&ts[at..], shift, 5)].concat();
        for soft in [true, false] {
            let limits: &[u64] = if soft { &[at as u64] } else { &[] };
            let opts = IndexOptions {
                soft_boundaries: std::sync::Arc::from(limits),
                ..IndexOptions::default()
            };
            let (got, sink) = indexed_with(joined.clone(), &opts);
            assert_eq!(lost(&got)[0], access, "{shift}");
            let marks: Vec<bool> = sink
                .messages
                .iter()
                .filter(|m| m.id.starts_with(MISSING))
                .map(|m| m.params.iter().any(|p| p.0 == "reconstructed"))
                .collect();
            assert_eq!(marks, [soft], "{shift}");
        }
        // Une perte loin de la limite ne porte pas la mention.
        let opts = IndexOptions {
            soft_boundaries: std::sync::Arc::from([map[20].packets[0] * 188].as_slice()),
            ..IndexOptions::default()
        };
        let (_, sink) = indexed_with(joined, &opts);
        assert_eq!(missing_reports(&sink).len(), 1);
    }
}

/// Image au début perdu à une limite reconstituée : son message en porte la mention, comme `ts-cc-gap`.
#[covers("LOST.PIC.01")]
#[test]
fn start_lost_at_a_reconstructed_boundary_is_marked() {
    let ts = split_heads(&load("h264_720p_nob"), VIDEO_PID);
    let map = picture_map(&ts, VIDEO_PID);
    let k = (40..map.len()).find(|&i| map[i].packets.len() > 8).unwrap();
    let p = &map[k].packets;
    let cut = amputated(&ts, &p[1..=3]);
    // Le 1er paquet reçu après la perte est au rang `p[4]` du flux intact.
    let after = (p[4] - 3) * 188;
    let far = map[k - 10].packets[0] * 188;
    for (limit, marked) in [(Some(after), true), (Some(far), false), (None, false)] {
        let opts = IndexOptions {
            soft_boundaries: limit.into_iter().collect(),
            ..IndexOptions::default()
        };
        let (_, sink) = indexed_with(cut.clone(), &opts);
        let marks: Vec<bool> = reports(&sink)
            .iter()
            .map(|m| m.params.iter().any(|p| p.0 == "reconstructed"))
            .collect();
        assert_eq!(marks, [marked], "{limit:?}");
    }
}

/// Début de tranche perdu à un passage des champs aux trames ou des trames aux champs, seul ou avec les
/// images qui suivent : une entrée par image, ni plus ni moins, et les champs reçus restent par paire.
#[covers("LOST.PIC.01", "LOST.PIC.03")]
#[test]
fn slice_start_lost_where_fields_meet_frames() {
    // Champs jusqu'à 9, trames de 10 à 19, champs de 20 à 29, trames ensuite.
    let fields = |i: usize| (i / 10).is_multiple_of(2);
    let ts = split_heads(
        &coded_pictures((0..50).map(|i| (fields(i), 3600))),
        VIDEO_PID,
    );
    let map = picture_map(&ts, VIDEO_PID);
    assert_eq!(map.len(), 50);
    let mut failures = Vec::new();
    for k in [8, 9, 10, 11, 18, 19, 20, 21, 28, 29, 30, 31] {
        let p = &map[k].packets;
        let starts = (0..p.len()).filter(|&i| ts[p[i] as usize * 188 + 1] & 0x40 != 0);
        // Le paquet qui suit l'en-tête PES de chaque AU de l'image ; puis, deux images de suite.
        let mut heads: Vec<Vec<u64>> = starts.map(|i| vec![p[i + 1]]).collect();
        heads.push(vec![p[1], map[k - 1].packets[1]]);
        for head in heads {
            for n in 0..=2 {
                let gone: Vec<usize> = (k + 1..=k + n).collect();
                let run: Vec<u64> = gone.iter().flat_map(|&i| map[i].packets.clone()).collect();
                assert!(n == 0 || !run.len().is_multiple_of(16));
                let (_, got, sink) = indexed(drop_packets(&ts, &[&head[..], &run].concat()));
                let want: Vec<_> = map
                    .iter()
                    .map(|m| (m.pres, m.pts, if fields(m.decode as usize) { 2 } else { 1 }))
                    .collect();
                let have: Vec<_> = got
                    .iter()
                    .map(|g| (g.entry.pres_idx, g.au.pts_raw, g.au.fields))
                    .collect();
                let added: Vec<usize> = (0..got.len())
                    .filter(|&i| {
                        got[i]
                            .start_lost()
                            .is_some_and(|l| l.why == LostWhy::Nothing)
                    })
                    .collect();
                // Le genre d'une image dont rien n'est reçu est celui de sa voisine.
                let same = have.len() == want.len()
                    && (0..want.len()).all(|i| {
                        have[i] == want[i]
                            || (gone.contains(&i)
                                && (have[i].0, have[i].1) == (want[i].0, want[i].1))
                    });
                let said: Vec<_> = missing_reports(&sink).into_iter().map(|r| r.2.1).collect();
                let counted = if n == 0 {
                    vec![]
                } else {
                    vec![Param::UInt(n as u64)]
                };
                if !same || added != gone || said != counted {
                    let off = want.iter().zip(&have).position(|(w, h)| w != h);
                    failures.push(format!(
                        "image {k}, {head:?}, {n} de plus : {} images, {added:?}, {said:?}, écart {off:?}",
                        have.len()
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

const HEAD: &str = "ts-capture-starts-mid-picture";
const BEFORE_PMT: &str = "ts-pictures-before-pmt";

/// Vidéos coupées à chaque endroit de leurs premières images.
const CUT: [&str; 5] = [
    "h264_720p_nob",
    "h264_720p_closed",
    "h264_720p_recovery",
    "hevc_720p_open_gop",
    "mpeg2_576i_open",
];
/// Images coupées, au début de chaque vidéo.
const CUT_PICTURES: usize = 60;

/// Un paquet perdu parmi ceux des 60 premières images, tables et autres pistes comprises : autant
/// d'images que dans le flux intact, et les horodatages lus sont les siens, dans le même ordre. `tried` choisit
/// les paquets : rang dans le fichier, et rang dans l'image, compté du début ou de la fin selon le plus proche
/// (`None` : pas de la vidéo).
fn lose_one_packet(tried: impl Fn(u64, Option<usize>) -> bool) {
    const PICTURES: usize = 60;
    for name in ["h264_720p_closed", "hevc_720p_open_gop", "mpeg2_576i_open"] {
        let ts = load(name);
        // De quoi juger la dernière perte, sans relire tout le fichier à chaque essai.
        let end = picture_map(&ts, VIDEO_PID)[PICTURES + 20].packets[0] as usize * 188;
        let ts = &ts[..end];
        let map = picture_map(ts, VIDEO_PID);
        let edge = |n: u64| {
            let own = map
                .iter()
                .find_map(|p| Some((p, p.packets.binary_search(&n).ok()?)));
            own.map(|(p, i)| i.min(p.packets.len() - 1 - i))
        };
        let last = map[PICTURES].packets[0];
        let packets: Vec<u64> = (0..last).filter(|&n| tried(n, edge(n))).collect();
        assert!(packets.len() > PICTURES, "{name}");
        in_parallel(packets.len(), |i| {
            let n = packets[i];
            let what = format!("{name}, paquet {n}");
            let cut = drop_packets(ts, &[n]);
            assert_eq!(cut.len(), ts.len() - 188, "{what}");
            let (_, got, _) = indexed(cut);
            // Sans la 1re PAT ou la 1re PMT, les images d'avant la suivante ne sont pas indexées.
            let table = [0, common::PMT_PID].contains(&common::pid_of(&ts[n as usize * 188..]));
            let fewer = got.len() < map.len() && table;
            assert!(
                got.len() == map.len() || fewer,
                "{what} : {} images",
                got.len()
            );
            let mut intact = map.iter();
            for g in got.iter().filter(|g| g.au.pts_source == StampSource::Read) {
                let read = (g.au.pts_raw, g.au.dts);
                assert!(
                    intact.any(|m| (m.pts, Some(m.dts)) == read),
                    "{what} : {read:?} n'est pas du flux, ou pas à sa place"
                );
            }
        });
    }
}

/// Les tables et les autres pistes, les deux premiers et les deux derniers paquets de chaque image, et un paquet
/// sur 32.
#[covers("LOST.PIC.01", "LOST.PIC.03")]
#[test]
fn a_lost_packet_adds_no_picture() {
    lose_one_packet(|n, edge| edge.is_none_or(|e| e < 2) || n.is_multiple_of(32));
}

/// Tous les paquets, l'un après l'autre.
#[test]
#[ignore = "19 644 indexations, plus de 7 min sur huit fils : à lancer à la main (docs/25-mesures-m8f-bis.md §2)"]
fn any_lost_packet_adds_no_picture() {
    lose_one_packet(|_, _| true);
}

/// Applique `f` à chaque rang de `0..n`, sur huit fils.
fn in_parallel(n: usize, f: impl Fn(usize) + Sync) {
    let f = &f;
    std::thread::scope(|s| {
        for first in 0..8 {
            s.spawn(move || (first..n).step_by(8).for_each(f));
        }
    });
}

/// Empreinte (FNV-1a) des entrées et des messages.
fn fingerprint(got: &[Got], sink: &VecSink) -> u64 {
    let entries = got.iter().map(|g| format!("{:?} {:?}", g.entry, g.au));
    let messages = sink.messages.iter().map(|m| format!("{m:?}"));
    entries
        .chain(messages)
        .flat_map(String::into_bytes)
        .fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        })
}

/// Capture qui commence sur un début d'image, à chacune des premières : mêmes entrées, numéros et
/// messages qu'à 47ca4354, avant que les octets de tête soient comptés.
#[covers("LOST.PIC.02")]
#[test]
fn cut_on_a_picture_start_is_unchanged() {
    const BEFORE: [u64; 5] = [
        0x4ab0_45bf_ddf4_6444,
        0x7a1f_4655_3552_98de,
        0x705c_e210_1a6a_3e4b,
        0x8553_a2de_0a98_3dad,
        0x0616_bccc_6c29_d01f,
    ];
    let now = CUT.map(|name| {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        let all: Vec<std::sync::OnceLock<u64>> = (0..CUT_PICTURES)
            .map(|_| std::sync::OnceLock::default())
            .collect();
        in_parallel(CUT_PICTURES, |k| {
            let (_, got, sink) = indexed(cut_before(&ts, map[k].packets[0]));
            assert_eq!(got.len(), map.len() - k, "{name}, image {k}");
            all[k].set(fingerprint(&got, &sink)).unwrap();
        });
        all.iter().fold(0, |h: u64, one| {
            h.wrapping_mul(31).wrapping_add(*one.get().unwrap())
        })
    });
    assert_eq!(now, BEFORE, "{now:#x?}");
}

type Said<'a> = (Option<u32>, &'a [(&'static str, Param)]);

/// Messages `id` de la vidéo : image, et paramètres après le PID.
fn said<'a>(sink: &'a VecSink, id: &str) -> Vec<Said<'a>> {
    sink.messages
        .iter()
        .filter(|m| m.id == id)
        .map(|m| {
            assert_eq!(
                (m.severity, m.family, m.pid),
                (Severity::Info, Family::Video, Some(VIDEO_PID))
            );
            assert!(m.offset.is_some());
            assert_eq!(m.params[0], ("pid", Param::Pid(VIDEO_PID)));
            (m.decode_idx, &m.params[1..])
        })
        .collect()
}

/// La vidéo commence par la fin d'une image, de `packets` paquets, coupée pour la raison `why` ; `rest` :
/// PTS des images qui la suivent, tous lus. Rend la 1re entrée.
fn assert_head<'a>(
    got: &'a [Got],
    sink: &VecSink,
    (why, packets): (LostWhy, usize),
    rest: &[SourcePicture],
    what: &str,
) -> &'a Got {
    let head = got.first().expect(what);
    let lost_start = LostStart {
        why,
        count: LostCount::One,
        packets: None,
    };
    assert_eq!(head.start_lost(), Some(lost_start), "{what}");
    assert_eq!(lost(got), [0], "{what}");
    assert_eq!(
        (head.entry.picture, head.entry.rap, head.entry.leading),
        (PictureType::Unknown, RapKind::None, Leading::None),
        "{what}"
    );
    assert!(head.au.damaged && head.au.pts_estimated && head.au.dts.is_none());
    let read: Vec<_> = got[1..].iter().map(|g| (g.au.pts_raw, g.au.dts)).collect();
    let intact: Vec<_> = rest.iter().map(|m| (m.pts, Some(m.dts))).collect();
    assert_eq!(read, intact, "{what} : images suivantes");
    assert!(got[1..].iter().all(|g| !g.au.damaged), "{what}");
    // Toujours inconnu : montrée en tête.
    assert_eq!(
        (head.au.pts_source, head.entry.pres_idx),
        (StampSource::Unknown, 0),
        "{what}"
    );
    let said = said(sink, HEAD);
    let name = match why {
        LostWhy::BeforePmt | LostWhy::NearPmt => "before_pmt",
        LostWhy::PesStart => "pes_start",
        _ => "capture_start",
    };
    let params = [
        ("bytes", Param::UInt(u64::from(head.au.size))),
        ("packets", Param::UInt(packets as u64)),
        ("why", Param::Text(name.into())),
    ];
    assert_eq!(said, [(Some(0), &params[..])], "{what}");
    assert!(missing_reports(sink).is_empty() && reports(sink).is_empty());
    head
}

/// Rangs où couper l'image `p` : au quart, à la moitié, aux trois quarts et au dernier paquet.
fn cuts(p: &SourcePicture) -> BTreeSet<usize> {
    let n = p.packets.len();
    let at = [n / 4, n / 2, 3 * n / 4, n - 1];
    at.into_iter().filter(|&j| j > 0).collect()
}

/// Coupée n'importe où dans une image, la capture commence par une entrée au PTS inconnu, et
/// toutes les autres gardent les leurs.
#[covers("LOST.PIC.02")]
#[test]
fn every_cut_is_right_or_unknown() {
    for name in CUT {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        in_parallel(CUT_PICTURES, |k| {
            let p = &map[k];
            for j in cuts(p) {
                let what = format!("{name}, image {k} ({}), paquet {j}", p.kind);
                let cut = cut_before(&ts, p.packets[j]);
                assert!(cut.len() < ts.len(), "{what}");
                let (idx, got, sink) = indexed(cut.clone());
                let why = (LostWhy::CaptureStart, p.packets.len() - j);
                let head = assert_head(&got, &sink, why, &map[k + 1..], &what);
                assert_eq!(head.au.dts_estimated, Some(p.dts), "{what}");
                // Relue, elle a tous ses octets.
                let (mut buf, mut es) = (Vec::new(), EsMap::default());
                idx.read_entry(&MemSource::new(cut), VIDEO_PID, &head.au, &mut buf, &mut es)
                    .unwrap();
                assert_eq!(buf.len(), head.au.size as usize, "{what}");
            }
        });
    }
}

/// Une I de GOP ouvert et une B dont la référence précède le fichier laissent la même place vide devant les
/// mêmes images : ce qui est la place de l'une n'est pas celle de l'autre. Les deux restent inconnues.
#[covers("LOST.PIC.02")]
#[test]
fn never_takes_a_neighbour_hole() {
    let ts = load("h264_720p_recovery");
    let map = picture_map(&ts, VIDEO_PID);
    let step = 3600;
    // Instants des 3 images qui suivent `k`, comptés depuis son DTS.
    let next = |k: usize| -> Vec<(i64, i64)> {
        let after = map[k + 1..k + 4].iter();
        after
            .map(|m| (m.pts - map[k].dts, m.dts - map[k].dts))
            .collect()
    };
    let i = (1..CUT_PICTURES)
        .find(|&k| map[k].kind == 'I' && map[k + 1].pts < map[k].pts)
        .unwrap();
    let b = (1..CUT_PICTURES)
        .find(|&k| map[k].kind == 'B' && next(k) == next(i))
        .unwrap();
    // La place vide est à l'I, mais à la P d'avant la B.
    let hole = |k: usize| map[k].dts + 2 * step;
    assert_eq!((map[i].pts, map[b - 1].pts), (hole(i), hole(b)));
    assert_ne!(map[b].pts, hole(b));
    for k in [i, b] {
        let p = &map[k];
        for j in cuts(p) {
            let what = format!("image {k}, paquet {j}");
            let (_, got, sink) = indexed(cut_before(&ts, p.packets[j]));
            assert!(got.iter().all(|g| g.au.pts_raw != hole(k)), "{what}");
            let why = (LostWhy::CaptureStart, p.packets.len() - j);
            assert_head(&got, &sink, why, &map[k + 1..], &what);
        }
    }
}

/// Premier PTS plus petit que le pas, ou juste avant le retour à zéro : le DTS de la tête est négatif,
/// les suivants sont ceux d'une capture qui commence à l'image suivante.
#[covers("LOST.PIC.02")]
#[test]
fn head_before_a_small_pts() {
    for name in ["h264_720p_nob", "h264_720p_recovery"] {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        let k = (1..CUT_PICTURES)
            .find(|&k| map[k].kind == 'I' && (name.ends_with("nob") || map[k + 1].pts < map[k].pts))
            .unwrap();
        let half = map[k].packets.len() / 2;
        // Le 1er DTS lu vaut 100, ou l'horloge repasse par zéro entre les images qui suivent.
        for first in [100, (1 << 33) - 5000] {
            let shift = (first - map[k + 1].dts).cast_unsigned() & common::MASK_33;
            let mut moved = ts.clone();
            common::shift_pes_pts(&mut moved, VIDEO_PID, shift);
            common::shift_pcr(&mut moved, shift);
            let (_, after, _) = indexed(cut_before(&moved, map[k + 1].packets[0]));
            let (_, got, sink) = indexed(cut_before(&moved, map[k].packets[half]));
            let what = format!("{name}, DTS {first}");
            assert_eq!(said(&sink, HEAD).len(), 1, "{what}");
            assert_eq!(got[1].au.dts, Some(first), "{what}");
            assert_eq!(got[0].au.dts_estimated, Some(first - 3600), "{what}");
            let own = |g: &Got| (g.au.pts, g.au.pts_raw, g.au.dts, g.au.size, g.entry.picture);
            assert!(got[1..].iter().map(own).eq(after.iter().map(own)), "{what}");
        }
    }
}

/// Fin d'image embrouillée, ou image entière dont seul le début l'est : aucune entrée.
#[covers("LOST.PIC.02", "LOST.MSG.01")]
#[test]
fn scrambled_head_creates_nothing() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let k = (1..map.len()).find(|&k| map[k].kind == 'I').unwrap();
    let p = &map[k].packets;
    for (from, hidden) in [(p[2], &p[2..]), (p[0], &p[..1])] {
        let mut cut = ts.clone();
        scramble(&mut cut, hidden);
        assert_ne!(cut, ts);
        let (_, got, sink) = indexed(cut_before(&cut, from));
        assert!(said(&sink, HEAD).is_empty() && lost(&got).is_empty());
        let pts: Vec<i64> = got.iter().map(|g| g.au.pts_raw).collect();
        let want: Vec<i64> = map[k + 1..].iter().map(|m| m.pts).collect();
        assert_eq!(pts, want);
    }
}

/// `ts` dont les PMT sont remplacées : chacune, devant le paquet donné, déclare la vidéo ou non.
fn with_pmts(ts: &[u8], tables: &[(u64, bool)]) -> Vec<u8> {
    use ma_ts::testutil::{pmt, psi_packets};
    let mut out = Vec::new();
    let mut tables = (0u8..).zip(tables).peekable();
    let mut removed = 0;
    for (n, p) in (0u64..).zip(ts.chunks(188)) {
        while let Some((version, &(_, video))) = tables.next_if(|t| t.1.0 == n) {
            let all: [(u8, u16, &[u8]); 2] = [(0x1B, VIDEO_PID, &[]), (0x0F, 0x1F0, &[])];
            let streams = if video { &all[..] } else { &all[1..] };
            let table = pmt(1, version, VIDEO_PID, &[], streams);
            out.extend(psi_packets(common::PMT_PID, &table, version).concat());
        }
        if common::pid_of(p) == common::PMT_PID {
            removed += 1;
        } else {
            out.extend_from_slice(p);
        }
    }
    assert!(tables.peek().is_none() && removed > 0);
    out
}

fn before_pmt(sink: &VecSink) -> Vec<u64> {
    let all = said(sink, BEFORE_PMT);
    all.iter()
        .map(|(_, params)| match params {
            [("pictures", Param::UInt(n)), ("packets", Param::UInt(p))] if p >= n => *n,
            other => panic!("{other:?}"),
        })
        .collect()
}

/// PMT reçue après des images entières : leur nombre est dit, aucune n'a d'entrée.
#[covers("LOST.MSG.01")]
#[test]
fn pmt_late_message_only() {
    let ts = load("h264_720p_closed");
    let map = picture_map(&ts, VIDEO_PID);
    let (_, intact, sink) = indexed(with_pmts(&ts, &[(map[0].packets[0], true)]));
    assert_eq!(intact.len(), map.len());
    assert!(before_pmt(&sink).is_empty() && said(&sink, HEAD).is_empty());
    // Sans PAT non plus avant les images : le compte part du 1er paquet.
    let table = |n: u64| common::pid_of(&ts[n as usize * 188..]) == 0;
    for k in [1, 7, 40] {
        for no_pat in [false, true] {
            let at = map[k].packets[0];
            let mut late = with_pmts(&ts, &[(at, true)]);
            if no_pat {
                let gone: Vec<u64> = (0..at).filter(|&n| table(n)).collect();
                // Une PAT doit revenir devant la PMT.
                let pat = &ts[gone[0] as usize * 188..][..188];
                let pmt = late
                    .chunks(188)
                    .position(|p| common::pid_of(p) == common::PMT_PID);
                late.splice(pmt.unwrap() * 188..pmt.unwrap() * 188, pat.iter().copied());
                let kept: Vec<u64> = (0..pmt.unwrap() as u64)
                    .filter(|&n| common::pid_of(&late[n as usize * 188..]) == 0)
                    .collect();
                late = drop_packets(&late, &kept);
            }
            let what = format!("image {k}, sans PAT : {no_pat}");
            let (_, got, sink) = indexed(late);
            assert_eq!(before_pmt(&sink), [k as u64], "{what}");
            assert!(
                said(&sink, HEAD).is_empty() && lost(&got).is_empty(),
                "{what}"
            );
            let pts: Vec<i64> = got.iter().map(|g| g.au.pts_raw).collect();
            let want: Vec<i64> = map[k..].iter().map(|m| m.pts).collect();
            assert_eq!(pts, want, "{what}");
        }
    }
}

/// PMT reçue au milieu d'une image dont le début est arrivé : c'est la table qui manquait, pas le début
/// du fichier.
#[covers("LOST.PIC.02", "LOST.MSG.01")]
#[test]
fn picture_across_the_pmt_says_so() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    // 25 images par seconde : 0, 0,4 s, puis 0,6 et 1 s.
    let (near, late) = (LostWhy::NearPmt, LostWhy::BeforePmt);
    for (k, why) in [(0, near), (10, near), (15, late), (25, late)] {
        let p = &map[k].packets;
        let half = p.len() / 2;
        let what = format!("image {k}");
        let (_, got, sink) = indexed(with_pmts(&ts, &[(p[half], true)]));
        let why = (why, p.len() - half);
        assert_head(&got, &sink, why, &map[k + 1..], &what);
        assert_eq!(before_pmt(&sink), [k as u64 + 1], "{what}");
    }
    // Une 2e PMT ajoute la vidéo : même si aucun début de PES n'a été vu, le fichier était commencé.
    let p = &map[25].packets;
    let first = map[0].packets[0];
    let late = with_pmts(&ts, &[(first, false), (p[3], true)]);
    let gone: Vec<u64> = (0..p[3] + 2)
        .filter(|&n| common::pid_of(&late[n as usize * 188..]) == VIDEO_PID)
        .collect();
    let cut = drop_packets(&late, &gone[..gone.len() - 2]);
    assert!(cut.len() < late.len());
    let (_, got, sink) = indexed(cut);
    assert_eq!(got[0].start_lost().unwrap().why, LostWhy::BeforePmt);
    assert_eq!(before_pmt(&sink), [0u64; 0]);
}

/// Un flux qui a perdu des paquets avant l'image, ou dont rien ne date la PMT : jamais un bord normal.
#[covers("LOST.PIC.02")]
#[test]
fn a_near_pmt_needs_a_clock_and_no_loss() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let p = &map[5].packets;
    let near = with_pmts(&ts, &[(p[p.len() / 2], true)]);
    let why = |ts: Vec<u8>| indexed(ts).1[0].start_lost().unwrap().why;
    assert_eq!(why(near.clone()), LostWhy::NearPmt);
    // Paquets de la vidéo entiers retirés dans une image d'avant.
    let lost = drop_packets(&near, &map[2].packets[1..3]);
    assert_eq!(why(lost), LostWhy::BeforePmt);
    // PCR d'avant la PMT, le 1er excepté.
    let is_pcr = |q: &[u8]| q[3] & 0x20 != 0 && q[4] > 0 && q[5] & 0x10 != 0;
    let pcrs: Vec<usize> = (0..near.len() / 188)
        .filter(|n| is_pcr(&near[n * 188..][..188]) && *n < p[0] as usize)
        .collect();
    assert!(pcrs.len() >= 3, "{pcrs:?}");
    let at = pcrs[1] * 188;
    // Nouvelle base de temps, annoncée par un paquet sans PCR.
    let mut told = near.clone();
    told[at + 5] = told[at + 5] & !0x10 | 0x80;
    assert_eq!(why(told), LostWhy::BeforePmt);
    // Horloge qui recule sans le dire : ce PCR est une demi-heure en avance (base sur 33 bits).
    let mut back = near.clone();
    back[at + 6] = back[at + 6].wrapping_add(10);
    assert_eq!(why(back), LostWhy::BeforePmt);
    // PCR retirés : `PCR_flag` à 0.
    let mut mute = near;
    for q in mute.as_chunks_mut::<188>().0 {
        if q[3] & 0x20 != 0 && q[4] > 0 {
            q[5] &= !0x10;
        }
    }
    assert_eq!(why(mute), LostWhy::BeforePmt);
}

/// PMT exactement entre deux images : aucune n'est coupée, mais l'index dit que la vidéo a commencé avant
/// elle, sauf si elle arrive aussitôt après le début du fichier, sans perte avant elle ; après elle, une perte
/// n'y change rien.
#[covers("LOST.PIC.02")]
#[test]
fn a_pmt_between_two_pictures_is_known() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let at = |k: usize| with_pmts(&ts, &[(map[k].packets[0], true)]);
    let begun = |ts: Vec<u8>| {
        let (index, got, _) = indexed(ts);
        assert!(got.iter().all(|g| g.start_lost().is_none()));
        index.with_video(VIDEO_PID, VideoIndex::begun_before_pmt)
    };
    // 25 images par seconde.
    for (k, late) in [(0, false), (5, false), (25, true)] {
        assert_eq!(begun(at(k)), Some(late), "image {k}");
    }
    assert_eq!(
        begun(drop_packets(&at(5), &map[2].packets[1..3])),
        Some(true)
    );
    // Une image d'après, PMT comprise dans le décalage.
    let inside: Vec<u64> = map[8].packets[1..3].iter().map(|p| p + 1).collect();
    assert_eq!(begun(drop_packets(&at(5), &inside)), Some(false));
}

/// La capture commence dans une image, et la PMT arrive avant sa fin : son début est bien avant le
/// fichier (R14).
#[covers("LOST.PIC.02")]
#[test]
fn late_pmt_in_the_first_picture_is_a_capture_start() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let k = (1..map.len()).find(|&k| map[k].kind == 'I').unwrap();
    let p = &map[k].packets;
    let (cut, pmt) = (p[p.len() / 4], p.len() / 2);
    let late = with_pmts(&ts, &[(p[pmt], true)]);
    // Coupe avant la table : elle n'a pas décalé les paquets d'avant elle, sauf les PMT retirées.
    let own = |ts: &[u8], n: u64| {
        let before = ts[..n as usize * 188].chunks(188);
        before
            .filter(|q| common::pid_of(q) == common::PMT_PID)
            .count() as u64
    };
    let from = cut - own(&ts, cut);
    // Dernière PAT d'avant : le compteur de la suivante la continue.
    let (before, after) = late.split_at(from as usize * 188);
    let mut pats = before.chunks(188).filter(|q| common::pid_of(q) == 0);
    let capture = [pats.next_back().unwrap(), after].concat();
    let (_, got, sink) = indexed(capture);
    let why = (LostWhy::CaptureStart, p.len() - pmt);
    assert_head(&got, &sink, why, &map[k + 1..], "PMT dans l'image");
    assert_eq!(before_pmt(&sink), [0u64; 0]);
}

/// Une vidéo retirée puis revenue au milieu d'une image : la capture n'y commence pas.
#[covers("LOST.PIC.02")]
#[test]
fn returning_pid_has_no_head() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let back = &map[50].packets;
    let tables = [
        (map[0].packets[0], true),
        (map[30].packets[0], false),
        (back[back.len() / 2], true),
    ];
    let (_, got, sink) = indexed(with_pmts(&ts, &tables));
    assert_eq!(got.len(), 30 + map.len() - 51);
    assert!(lost(&got).is_empty() && said(&sink, HEAD).is_empty() && before_pmt(&sink).is_empty());
}

/// Une vidéo qui apparaît au milieu d'une image après une jonction déclarée n'a pas de tête.
#[covers("LOST.PIC.02")]
#[test]
fn junction_has_no_head() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let p = &map[25].packets;
    let cut = cut_before(&ts, p[p.len() / 2]);
    let (_, got, _) = indexed(cut.clone());
    assert_eq!(lost(&got), [0]);
    // Jonction devant la tête, ou dedans.
    for junction in [0, 6 * 188] {
        let opts = IndexOptions {
            discontinuities: ma_core::Discontinuities::new(vec![junction]),
            ..IndexOptions::default()
        };
        let (got, sink) = indexed_with(cut.clone(), &opts);
        assert!(lost(&got).is_empty() && said(&sink, HEAD).is_empty());
        assert_eq!(got.len(), map.len() - 26);
    }
}

/// Perte réelle entre la tête et le premier PES : la tête s'arrête à elle, et une entrée au nombre inconnu
/// la suit, avec les octets reçus après la perte. De l'embrouillage seul n'ajoute rien.
#[covers("LOST.PIC.02", "LOST.PIC.03")]
#[test]
fn loss_after_the_head_is_an_unknown_count() {
    for name in ["h264_720p_recovery", "mpeg2_576i_open"] {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        let k = (1..map.len()).find(|&k| map[k].kind == 'I').unwrap();
        let (p, q) = (&map[k].packets, &map[k + 1].packets);
        let (half, n) = (p.len() / 2, p.len());
        // Paquets perdus, paquets de la suite, 1re image lue, paquets de la tête.
        let cases = [
            ("dans l'image", vec![p[half + 1]], n - half - 2, k + 1, 1),
            ("fin de l'image", vec![p[n - 1]], 0, k + 1, n - half - 1),
            (
                "avec un début de PES",
                vec![p[n - 1], q[0], q[1]],
                q.len() - 2,
                k + 2,
                n - half - 1,
            ),
        ];
        for (case, gone, tail, first, head) in cases {
            let what = format!("{name}, {case}");
            let cut = cut_before(&amputated(&ts, &gone), p[half]);
            let (idx, got, sink) = indexed(cut.clone());
            assert_eq!(lost(&got), [0, 1], "{what}");
            let one = LostStart {
                why: LostWhy::CaptureStart,
                count: LostCount::One,
                packets: None,
            };
            let unknown = LostStart {
                why: if tail == 0 {
                    LostWhy::Nothing
                } else {
                    LostWhy::PesStart
                },
                count: LostCount::Unknown(CountDoubt::VariableRate),
                packets: Some(gone.len() as u8),
            };
            assert_eq!(got[0].start_lost(), Some(one), "{what}");
            assert_eq!(got[1].start_lost(), Some(unknown), "{what}");
            for (i, g) in got[..2].iter().enumerate() {
                assert_eq!(g.entry.pres_idx as usize, i, "{what}");
                assert_eq!(g.au.pts_source, StampSource::Unknown, "{what}");
                assert_eq!((g.au.dts, g.au.dts_estimated), (None, None), "{what}");
                let (mut buf, mut es) = (Vec::new(), EsMap::default());
                idx.read_entry(
                    &MemSource::new(cut.clone()),
                    VIDEO_PID,
                    &g.au,
                    &mut buf,
                    &mut es,
                )
                .unwrap();
                assert_eq!(buf.len(), g.au.size as usize, "{what}");
            }
            assert_eq!(got[1].au.size == 0, tail == 0, "{what}");
            let said = said(&sink, HEAD);
            assert_eq!(said.len(), 1, "{what}");
            assert_eq!(
                said[0].1[1],
                ("packets", Param::UInt(head as u64)),
                "{what}"
            );
            assert_eq!(
                missing_reports(&sink),
                [(
                    "ts-picture-missing-unknown",
                    Some(1),
                    ("why", Param::Text("variable_rate".into()))
                )],
                "{what}"
            );
            let read: Vec<_> = got[2..].iter().map(|g| (g.au.pts_raw, g.au.dts)).collect();
            let intact: Vec<_> = map[first..].iter().map(|m| (m.pts, Some(m.dts))).collect();
            assert_eq!(read, intact, "{what}");
        }
        // Embrouillage seul.
        let mut hidden = ts.clone();
        scramble(&mut hidden, &[p[half + 1]]);
        assert_ne!(hidden, ts);
        let (_, got, sink) = indexed(cut_before(&hidden, p[half]));
        let why = (LostWhy::CaptureStart, n - half - 1);
        let head = assert_head(&got, &sink, why, &map[k + 1..], name);
        assert_eq!(head.au.dts_estimated, None, "{name}");
    }
}

/// Une autre piste, dont le compteur montre les pertes que celui de la vidéo ne montre pas encore : un paquet
/// devant le paquet `first`, un devant `second`, un à la fin.
fn with_witness(ts: &[u8], first: usize, second: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let witness = |cc| ma_ts::testutil::packet(0x1F0, false, cc, None, &[0x55; 184]);
    for (n, p) in ts.chunks(188).enumerate() {
        if n == first {
            out.extend(witness(0));
        }
        if n == second {
            out.extend(witness(1));
        }
        out.extend_from_slice(p);
        if n == second + 3 {
            out.extend(witness(2));
        }
    }
    assert_eq!(out.len(), ts.len() + 3 * 188);
    out
}

/// « Début avant le fichier » est un bord normal : il faut que rien n'ait été perdu ni illisible avant le
/// 1er octet de l'image. Ici le fichier commence sur un début d'image, et c'est son 1er paquet qui manque.
#[covers("LOST.PIC.02")]
#[test]
fn a_damaged_start_is_not_a_capture_start() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let k = (1..map.len()).find(|&k| map[k].kind == 'I').unwrap();
    // Bourrage devant : la recherche du format ne doit pas commencer après le paquet abîmé.
    let mut whole = ma_ts::testutil::packet(0x1FFF, false, 0, None, &[]).repeat(20);
    whole.extend(cut_before(&ts, map[k].packets[0]));
    let n = map[k].packets.len();
    let at = whole
        .chunks(188)
        .position(|p| common::pid_of(p) == VIDEO_PID)
        .unwrap();
    let edited = |edit: &dyn Fn(&mut [u8])| {
        let mut out = whole.clone();
        edit(&mut out[at * 188..][..188]);
        assert_ne!(out, whole);
        out
    };
    let witnessed = with_witness(&whole, at, at);
    // Le témoin est devant la vidéo : perdu avec elle, son compteur saute.
    let loss = drop_packets(&witnessed, &[at as u64 + 1, at as u64 + 2]);
    assert_eq!(loss.len(), witnessed.len() - 2 * 188);
    let mut junk = whole.clone();
    junk.splice(at * 188..(at + 1) * 188, [0x11; 100]);
    let cases = [
        ("TEI", edited(&|p| p[1] |= 0x80)),
        ("synchro fausse", edited(&|p| p[0] = 0)),
        (
            "champ d'adaptation invalide",
            edited(&|p| {
                p[3] |= 0x30;
                p[4] = 250;
            }),
        ),
        ("perte montrée par une autre piste", loss),
        ("octets parasites", junk),
    ];
    let whys = cases.each_ref().map(|(what, cut)| {
        let (_, got, _) = indexed(cut.clone());
        (*what, got[0].start_lost().map(|l| l.why))
    });
    assert_eq!(whys, whys.map(|(what, _)| (what, Some(LostWhy::PesStart))));
    for (what, cut) in cases {
        let (_, got, sink) = indexed(cut);
        let why = (LostWhy::PesStart, n - 1);
        assert_head(&got, &sink, why, &map[k + 1..], what);
    }

    // Rien de perdu avant l'image : la capture y commence, même si le fichier commence dans un paquet ou
    // perd ensuite des paquets d'une autre piste.
    let half = cut_before(&ts, map[k].packets[n / 2]);
    let witnessed = with_witness(&half, half.len() / 188 - 2000, half.len() / 188 - 1000);
    let later = witnessed
        .chunks(188)
        .position(|p| p[3] & 0x0F == 1 && common::pid_of(p) == 0x1F0);
    let later = drop_packets(&witnessed, &[later.unwrap() as u64]);
    let mut partial = vec![0x11; 100];
    partial.extend(&half);
    for (what, cut) in [
        ("entière", half),
        ("perte plus loin", later),
        ("fin de paquet", partial),
    ] {
        let (_, got, sink) = indexed(cut);
        let why = (LostWhy::CaptureStart, n - n / 2);
        assert_head(&got, &sink, why, &map[k + 1..], what);
    }
}

/// Les textes disent ce qui est compté (des débuts de PES), et la raison d'un début perdu.
#[covers("LOST.MSG.01")]
#[test]
fn messages_say_what_is_counted() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../locales");
    for (lang, starts, image) in [
        ("fr", "débuts de PES", "image"),
        ("en", "PES starts", "picture"),
    ] {
        let all = std::fs::read_to_string(format!("{root}/{lang}/engine.ftl")).unwrap();
        let text = |id: &str| {
            let from = all.find(&format!("\n{id} = ")).unwrap() + 1;
            let end = all[from..].find("\nts-").unwrap();
            all[from..from + end]
                .replace(id, "")
                .replace("$pictures", "")
        };
        let before = text(BEFORE_PMT);
        assert!(
            before.contains(starts) && !before.contains(image),
            "{before}"
        );
        assert!(text(HEAD).contains("[pes_start]"), "{lang}");
    }
}

/// Vidéo codée en champs. Coupée dans le 2e champ d'une image, elle a une tête ; dans le 1er, le 2e fait
/// l'image à lui seul. Les suivantes restent par paire.
#[covers("LOST.PIC.02")]
#[test]
fn cut_in_a_field_keeps_one_entry_per_picture() {
    let ts = paired_fields(60);
    let map = picture_map(&ts, VIDEO_PID);
    for k in [0, 1, 5, 11, 12, 13, 20] {
        let p = &map[k].packets;
        let opens: Vec<usize> = (0..p.len())
            .filter(|&i| ts[p[i] as usize * 188 + 1] & 0x40 != 0)
            .collect();
        assert_eq!(opens.len(), 2);
        for (second, at) in [(false, opens[0] + 2), (true, opens[1] + 2)] {
            let what = format!("image {k}, 2e champ : {second}");
            let cut = cut_before(&ts, p[at]);
            let (idx, got, sink) = indexed(cut.clone());
            assert_eq!(got.len(), map.len() - k, "{what}");
            assert_eq!(said(&sink, HEAD).len(), 1, "{what}");
            // Rien n'est perdu : la capture commence là, dans les deux cas.
            assert_eq!(lost(&got), [0], "{what}");
            let start = got[0].start_lost().unwrap();
            assert_eq!(start.why, LostWhy::CaptureStart, "{what}");
            assert_eq!(start.count, LostCount::One, "{what}");
            assert!(got[0].au.damaged, "{what}");
            let read = got[0].au.pts_source == StampSource::Read;
            assert_eq!(read, !second, "{what}");
            assert!(reports(&sink).is_empty() && missing_reports(&sink).is_empty());
            let (mut buf, mut es) = (Vec::new(), EsMap::default());
            idx.read_entry(
                &MemSource::new(cut),
                VIDEO_PID,
                &got[0].au,
                &mut buf,
                &mut es,
            )
            .unwrap();
            assert_eq!(es.loss_packet(), None, "{what} : perte imaginaire");
            for (g, m) in got[1..].iter().zip(&map[k + 1..]) {
                assert_eq!((g.au.pts_raw, g.au.fields), (m.pts, 2), "{what}");
                assert!(!g.au.damaged, "{what}");
            }
        }
    }
}

/// Perte entre un 1er champ coupé et le 2e champ lu : rien ne dit qu'ils sont de la même image. La tête et la
/// perte ont chacune leur entrée, et le 2e champ fait une image à lui seul.
#[covers("LOST.PIC.02")]
#[test]
fn loss_between_a_cut_field_and_the_next_one() {
    let ts = paired_fields(60);
    let map = picture_map(&ts, VIDEO_PID);
    for k in [1, 12, 20] {
        let p = &map[k].packets;
        let cut = cut_before(&amputated(&ts, &[p[2]]), p[1]);
        let (_, got, sink) = indexed(cut);
        assert_eq!(lost(&got), [0, 1], "image {k}");
        assert_eq!(got.len(), map.len() - k + 2, "image {k}");
        assert_eq!(missing_reports(&sink).len(), 1, "image {k}");
        assert!(got[2].au.damaged && got[2].au.fields == 1, "image {k}");
        for (g, m) in got[3..].iter().zip(&map[k + 1..]) {
            assert_eq!((g.au.pts_raw, g.au.fields), (m.pts, 2), "image {k}");
            assert!(!g.au.damaged, "image {k}");
        }
    }
}

/// Coupe dans le 1er champ, puis paquet perdu ou embrouillé dans le 2e, après son début de tranche : la perte
/// ne se cache pas sous le début de la capture.
#[covers("LOST.PIC.02")]
#[test]
fn loss_in_the_field_after_the_cut_is_damage() {
    let ts = paired_fields(60);
    let map = picture_map(&ts, VIDEO_PID);
    for k in [1, 12, 20] {
        let p = &map[k].packets;
        let second = (1..p.len())
            .find(|&i| ts[p[i] as usize * 188 + 1] & 0x40 != 0)
            .unwrap();
        // Au milieu du 2e champ, ou son dernier paquet.
        for at in [p[second + 1], p[p.len() - 1]] {
            let mut hidden = ts.clone();
            scramble(&mut hidden, &[at]);
            assert_ne!(hidden, ts);
            for (case, ts) in [("perdu", amputated(&ts, &[at])), ("embrouillé", hidden)] {
                let what = format!("image {k}, paquet {at} {case}");
                let (_, got, sink) = indexed(cut_before(&ts, p[2]));
                assert_eq!(got[0].au.integrity, Integrity::Damaged, "{what}");
                assert!(got[0].au.damaged && lost(&got).is_empty(), "{what}");
                assert_eq!(got.len(), map.len() - k, "{what}");
                assert_eq!(said(&sink, HEAD).len(), 1, "{what}");
            }
        }
    }
}

/// Octets parasites dans la tête, que le compteur de la vidéo traverse sans saut : aucune image n'est dite
/// manquante.
#[covers("LOST.PIC.02", "LOST.PIC.03")]
#[test]
fn junk_in_the_head_loses_no_picture() {
    let ts = load("h264_720p_recovery");
    let map = picture_map(&ts, VIDEO_PID);
    let k = (1..map.len()).find(|&k| map[k].kind == 'I').unwrap();
    let p = &map[k].packets;
    let half = p.len() / 2;
    // Bourrage devant : la recherche du format ne doit pas commencer après les octets parasites.
    let mut whole = ma_ts::testutil::packet(0x1FFF, false, 0, None, &[]).repeat(20);
    whole.extend(cut_before(&ts, p[half]));
    let lead = whole.len() as u64 / 188 - (ts.len() as u64 / 188 - p[half]);
    // Au milieu de la tête, puis juste devant l'image suivante.
    for at in [p[half + 2], map[k + 1].packets[0]] {
        let at = (at - p[half] + lead) as usize * 188;
        let mut junk = whole.clone();
        junk.splice(at..at, [0x11; 100]);
        let (_, got, sink) = indexed(junk);
        assert!(sink.messages.iter().any(|m| m.id == "ts-resync"));
        let why = (LostWhy::CaptureStart, p.len() - half);
        let head = assert_head(&got, &sink, why, &map[k + 1..], "octets parasites");
        assert_eq!(head.au.dts_estimated, None);
    }
}

/// Un paquet de la tête envoyé trois fois : rien n'est perdu, la tête va jusqu'au premier PES.
#[covers("LOST.PIC.02", "LOST.PIC.03")]
#[test]
fn repeated_packet_in_the_head_loses_nothing() {
    let ts = load("h264_720p_recovery");
    let map = picture_map(&ts, VIDEO_PID);
    let k = (1..map.len()).find(|&k| map[k].kind == 'I').unwrap();
    let p = &map[k].packets;
    let half = p.len() / 2;
    // Au milieu de la tête, son 1er paquet, son dernier.
    for at in [p[half + 1], p[half], p[p.len() - 1]] {
        let mut again = ts.clone();
        let from = at as usize * 188;
        let copies = ts[from..from + 188].repeat(2);
        again.splice(from..from, copies);
        assert_eq!(again.len(), ts.len() + 2 * 188);
        let (_, got, sink) = indexed(cut_before(&again, p[half]));
        // La 3e copie compte dans les octets, comme au milieu d'un flux.
        let why = (LostWhy::CaptureStart, p.len() - half + 1);
        let head = assert_head(&got, &sink, why, &map[k + 1..], "paquet répété");
        assert_eq!(head.au.dts_estimated, Some(map[k].dts));
    }
}

/// La tête a les mêmes instants, que l'index soit publié à chaque paquet ou seulement à la fin.
#[covers("LOST.PIC.02")]
#[test]
fn publish_period_keeps_the_head() {
    for name in ["h264_720p_recovery", "h264_720p_nob"] {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        let k = (1..map.len()).find(|&k| map[k].kind == 'I').unwrap();
        let p = &map[k].packets;
        let half = p.len() / 2;
        let whole = cut_before(&ts, p[half]);
        let lossy = cut_before(&amputated(&ts, &[p[half + 1]]), p[half]);
        let run = |cut: &[u8], entries: &[usize], every, chunk_size| {
            let opts = IndexOptions {
                publish_every: every,
                chunk_size,
                ..IndexOptions::default()
            };
            let (got, sink) = indexed_with(cut.to_vec(), &opts);
            assert_eq!(lost(&got), entries);
            fingerprint(&got, &sink)
        };
        for (cut, entries) in [(&whole, &[0][..]), (&lossy, &[0, 1])] {
            let each = run(cut, entries, std::time::Duration::ZERO, 188);
            let once = run(cut, entries, std::time::Duration::from_secs(3600), 4 << 20);
            assert_eq!(each, once, "{name}");
        }
    }
}

/// Image dont chacune dépend (`depends_on`).
fn causes(got: &[Got]) -> Vec<Option<usize>> {
    got.iter()
        .map(|g| {
            g.au.depends_on.map(|d| match d {
                DependsOn::Picture(d) => d as usize,
                DependsOn::AbsentSegment => panic!("segment absent"),
            })
        })
        .collect()
}

/// `cause` pour les images de décodage `images`, sauf celles au début perdu ; rien pour les autres.
fn tainted(got: &[Got], images: impl Fn(usize) -> bool, cause: usize) -> Vec<Option<usize>> {
    (0..got.len())
        .map(|i| (images(i) && got[i].start_lost().is_none()).then_some(cause))
        .collect()
}

/// 1re image de `kind` à partir de `from`.
fn next_of(map: &[SourcePicture], kind: char, from: usize) -> usize {
    (from..map.len()).find(|&i| map[i].kind == kind).unwrap()
}

/// `ts` sans un paquet du milieu de l'image `k`, qui n'est donc qu'abîmée.
fn damaged_in(ts: &[u8], map: &[SourcePicture], k: usize) -> Vec<Got> {
    let gone = middles(ts, &map[k]);
    let (_, got, _) = indexed(amputated(ts, &gone[..1]));
    let damaged: Vec<usize> = (0..got.len()).filter(|&i| got[i].au.damaged).collect();
    assert_eq!((got.len(), damaged), (map.len(), vec![k]));
    assert_eq!(got[k].start_lost(), None);
    got
}

#[covers("LOST.UI.02")]
#[test]
fn healthy_pictures_depend_on_nothing() {
    for name in BASES {
        let (_, got, _) = indexed(load(name));
        assert!(causes(&got).iter().all(Option::is_none), "{name}");
    }
}

/// I perdue : toutes les P jusqu'à l'I suivante, exclue, la nomment.
#[covers("LOST.UI.02")]
#[test]
fn taint_runs_to_the_next_access() {
    let plain = load("h264_720p_nob");
    let split = split_heads(&plain, VIDEO_PID);
    for (ts, what) in [(&split, "début de tranche"), (&plain, "début de PES")] {
        let map = picture_map(ts, VIDEO_PID);
        let k = next_of(&map, 'I', 1);
        let next = next_of(&map, 'I', k + 1);
        let p = &map[k];
        let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
        let from = usize::from(slice > 0);
        let gone = &p.packets[from..=slice.max(from)];
        let (_, got, _) = indexed(amputated(ts, gone));
        assert_eq!(lost(&got), [k], "{what}");
        assert_ne!(got[next].entry.rap, RapKind::None);
        let want = tainted(&got, |i| i > k && i < next, k);
        assert_eq!(causes(&got), want, "{what}");
        // Une autre perte du même GOP ne change pas la cause.
        let two = [gone, &middles(ts, &map[k + 3])[..1]].concat();
        let (_, got, _) = indexed(drop_packets(ts, &two));
        assert!(got[k + 3].au.damaged && lost(&got) == [k]);
        assert_eq!(causes(&got), want, "{what}");
    }
}

/// Capture commencée dans une image : elle est la cause des images d'avant le premier point d'accès.
#[covers("LOST.UI.02")]
#[test]
fn capture_start_taints_to_the_first_access() {
    let ts = load("h264_720p_nob");
    let map = picture_map(&ts, VIDEO_PID);
    let k = next_of(&map, 'I', 1) + 4;
    let next = next_of(&map, 'I', k) - k;
    let p = &map[k].packets;
    let (_, got, _) = indexed(cut_before(&ts, p[p.len() / 2]));
    assert_eq!(lost(&got), [0]);
    assert_eq!(causes(&got), tainted(&got, |i| i > 0 && i < next, 0));
}

/// GOP ouvert : les images de tête du point d'accès suivant gardent la cause d'avant lui ; une
/// image de tête abîmée ne touche que les têtes suivantes.
#[covers("LOST.UI.02")]
#[test]
fn leading_pictures_keep_the_old_cause() {
    let mut most = 0;
    for name in [
        "hevc_720p_open_gop",
        "mpeg2_576i_open",
        "h264_720p_recovery",
    ] {
        let ts = split_heads(&load(name), VIDEO_PID);
        let map = picture_map(&ts, VIDEO_PID);
        let accesses: Vec<usize> = (1..map.len()).filter(|&i| map[i].kind == 'I').collect();
        let heads_of = |i: usize| -> Vec<usize> {
            (i + 1..map.len())
                .take_while(|&h| map[h].pres < map[i].pres)
                .collect()
        };
        // Le point d'accès qui a le plus d'images de tête, et la 1re P du GOP d'avant.
        let next = accesses[1..]
            .iter()
            .copied()
            .max_by_key(|&i| (heads_of(i).len(), map.len() - i))
            .unwrap();
        let heads = heads_of(next);
        assert!(!heads.is_empty(), "{name}");
        most = most.max(heads.len());
        let before = accesses.iter().rfind(|&&i| i < next).unwrap();
        let k = next_of(&map, 'P', *before);
        assert!(k < next, "{name}");
        let p = &map[k];
        let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
        let (_, got, _) = indexed(amputated(&ts, &p.packets[1..=slice]));
        assert_eq!(lost(&got), [k], "{name}");
        for &h in &heads {
            assert_eq!(got[h].entry.leading, Leading::Skippable, "{name}");
        }
        let touched = |i: usize| (i > k && i < next) || heads.contains(&i);
        assert_eq!(causes(&got), tainted(&got, touched, k), "{name}");

        let got = damaged_in(&ts, &map, heads[0]);
        let harmful = map[heads[0]].reference || name.starts_with("hevc");
        let after = |i: usize| harmful && heads[1..].contains(&i);
        assert_eq!(causes(&got), tainted(&got, after, heads[0]), "{name}");
    }
    assert!(most >= 2);
}

/// Rafraîchissement progressif : points de reprise 25, 50 et 75, fenêtres de 24 images. La marque
/// s'arrête où la reprise est complète ; un point approché n'arrête rien.
#[covers("LOST.UI.02")]
#[test]
fn intra_refresh_clears_at_recovery_end() {
    for (name, k, clean) in [
        ("h264_360p_intra_refresh", 10, 49),
        ("h264_360p_intra_refresh", 30, 74),
        ("hevc_recovery", 10, 100),
    ] {
        let ts = split_heads(&load(name), VIDEO_PID);
        let map = picture_map(&ts, VIDEO_PID);
        assert_eq!(map.len(), 100);
        let p = &map[k];
        let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
        let (_, got, _) = indexed(amputated(&ts, &p.packets[1..=slice]));
        assert_eq!(lost(&got), [k], "{name}");
        let want = tainted(&got, |i| i > k && i < clean, k);
        assert_eq!(causes(&got), want, "{name}, image {k}");
    }
}

/// B abîmée dont aucune image ne dépend : aucune marque. Une P abîmée en laisse une, comme toute image
/// HEVC, dont le rôle ne se lit pas à coup sûr.
#[covers("LOST.UI.02")]
#[test]
fn lost_non_reference_b_taints_nothing() {
    for (name, kind, reference) in [
        ("h264_720p_closed", 'B', false),
        ("h264_720p_closed", 'P', true),
        ("mpeg2_576i_closed", 'B', false),
        ("hevc_720p_main10", 'B', false),
    ] {
        let ts = load(name);
        let map = picture_map(&ts, VIDEO_PID);
        let i1 = next_of(&map, 'I', 1);
        let next = next_of(&map, 'I', i1 + 1);
        let k = (i1..next - 1)
            .find(|&i| {
                (map[i].kind, map[i].reference) == (kind, reference)
                    && !middles(&ts, &map[i]).is_empty()
            })
            .unwrap_or_else(|| panic!("{name} : aucune {kind}"));
        let got = damaged_in(&ts, &map, k);
        let harmful = reference || name.starts_with("hevc");
        let want = tainted(&got, |i| harmful && i > k && i < next, k);
        assert_eq!(causes(&got), want, "{name}, {kind} {k}");
    }
}
