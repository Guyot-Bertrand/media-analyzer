//! Images au début perdu : chaque amputation d'un flux est comparée à la carte de ses images avant
//! l'amputation (`ma_testkit::cut`, qui ne partage aucun code avec l'indexeur).

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation)]

mod common;

use std::collections::BTreeSet;

use common::index_bytes;
use ma_core::{
    Codec, Family, FrameEntry, Integrity, Leading, LostCount, LostStart, LostWhy, Message, Param,
    PictureType, RapKind, Severity, StampSource, VecSink,
};
use ma_es::framer;
use ma_io::testing::MemSource;
use ma_testkit::corpus_file;
use ma_testkit::cut::{
    SourcePicture, drop_packets, paired_fields, picture_map, scramble, split_heads,
};
use ma_testkit::tstd_mux::VIDEO_PID;
use ma_trace::covers;
use ma_ts::{
    AuInfo, EsMap, IndexOptions, PacketFormat, PacketScanner, PesAssembler, ScanEvent, TsIndex,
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
    let (idx, sink) = index_bytes(ts, &IndexOptions::default());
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
