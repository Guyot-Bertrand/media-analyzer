//! Détection du format et dénombrement des paquets sur le corpus généré.

// Lecture de valeurs hexadécimales de TSDuck : bornées par construction (PID 13 bits, type 8 bits).
#![allow(clippy::cast_possible_truncation)]

use std::collections::BTreeSet;
use std::process::Command;

use ma_core::{Codec, Message, VecSink};
use ma_io::ReadAt;
use ma_testkit::{corpus_file, tsduck_analyze};
use ma_ts::testutil::{pat, pmt, psi_packets};
use ma_ts::{
    AudioKind, PacketFormat, PacketScanner, ScannedPacket, StreamKind, StructureBuilder,
    TsStructure, parse_packet, probe,
};

/// Ouvre `name` et renvoie (format, offset, taille du fichier, nombre de paquets, messages).
fn scan(name: &str) -> (PacketFormat, u64, u64, u64, usize) {
    let path = corpus_file(name);
    let (src, format, start) = probe(&path).unwrap();
    let mut sink = VecSink::default();
    let mut sc = PacketScanner::new(&src, format, start, None);
    let mut n = 0;
    while let Some(p) = sc.next(&mut sink).unwrap() {
        assert_eq!(p.index, n);
        assert_eq!(
            p.offset,
            start + n * format.size() as u64,
            "offset du paquet {n}"
        );
        n += 1;
    }
    (format, start, src.len(), n, sink.messages.len())
}

#[ma_trace::covers("STRUCT.OPEN.01")]
#[test]
fn detects_188_204_208() {
    for (name, format) in [
        ("h264_720p_closed", PacketFormat::Ts188),
        ("ts204_h264", PacketFormat::Rs204),
        ("ts208_h264", PacketFormat::Ts208),
    ] {
        let (f, start, len, n, msgs) = scan(name);
        assert_eq!(f, format, "{name}");
        assert_eq!(start, 0, "{name}");
        assert_eq!(len % format.size() as u64, 0, "{name} non tronqué");
        assert_eq!(n, len / format.size() as u64, "{name}");
        assert_eq!(msgs, 0, "{name}");
    }
}

#[ma_trace::covers("STRUCT.OPEN.02")]
#[test]
fn detects_tts_and_flags_timing() {
    let (_, _, _, reference, _) = scan("h264_720p_closed");
    let (f, start, len, n, msgs) = scan("tts_h264");
    assert_eq!(f, PacketFormat::Tts192);
    assert!(!f.timing_reliable());
    assert_eq!(start, 4, "premier 0x47 après le préfixe horodaté");
    assert_eq!(n, reference);
    assert_eq!(n, len / 192);
    assert_eq!(msgs, 0);
}

/// Structure d'un fichier du corpus (tout le fichier est lu) et messages émis.
fn structure_of(name: &str) -> (TsStructure, Vec<Message>) {
    let path = corpus_file(name);
    let (src, format, start) = probe(&path).unwrap();
    let mut sink = VecSink::default();
    let mut sc = PacketScanner::new(&src, format, start, None);
    let mut b = StructureBuilder::new(format);
    while let Some(p) = sc.next(&mut sink).unwrap() {
        b.push(&p, &mut sink);
    }
    assert!(b.complete(), "{name} : PAT et PMT non vues");
    (b.structure(), sink.messages)
}

/// Couples (PID, nature) des flux du premier programme.
fn kinds(st: &TsStructure) -> Vec<(u16, StreamKind)> {
    st.programs[0]
        .streams
        .iter()
        .map(|s| (s.pid, s.kind))
        .collect()
}

#[ma_trace::covers("STRUCT.TREE.01")]
#[test]
fn reference_tree_has_expected_pids() {
    let (st, msgs) = structure_of("ts_ref");
    assert!(msgs.is_empty(), "{msgs:?}");
    assert_eq!(st.programs.len(), 1);
    assert_eq!(st.programs[0].number, 1);
    assert_eq!(
        kinds(&st),
        vec![
            (0x100, StreamKind::Video(Some(Codec::Hevc))),
            (0x101, StreamKind::Audio(Some(AudioKind::Aac))),
            (0x102, StreamKind::Audio(Some(AudioKind::Eac3))),
            (0x103, StreamKind::Subtitles),
            (0x1F4, StreamKind::Scte35),
        ]
    );
    let analysed: Vec<bool> = st.programs[0].streams.iter().map(|s| s.analysed).collect();
    assert_eq!(analysed, vec![true, false, false, false, false]);
}

/// Instants (ticks 27 MHz) des paquets à champ d'adaptation seul portant un PCR sur `pid`.
fn lone_pcrs(name: &str, pid: u16) -> Vec<u64> {
    let (src, format, start) = probe(&corpus_file(name)).unwrap();
    let mut sink = VecSink::default();
    let mut sc = PacketScanner::new(&src, format, start, None);
    let mut out = Vec::new();
    while let Some(p) = sc.next(&mut sink).unwrap() {
        let pcr = p.packet.adaptation.and_then(|a| a.pcr);
        if let (true, Some(pcr)) = (p.packet.header.pid == pid && p.packet.header.afc == 2, pcr) {
            out.push(pcr.ticks());
        }
    }
    out
}

#[ma_trace::covers("STRUCT.TREE.02")]
#[test]
fn pcr_on_video_and_on_dedicated_pid() {
    let (st, _) = structure_of("ts_ref");
    let prog = &st.programs[0];
    assert_eq!(prog.pcr_pid, Some(0x100));
    let carriers: Vec<u16> = prog
        .streams
        .iter()
        .filter(|s| s.carries_pcr)
        .map(|s| s.pid)
        .collect();
    assert_eq!(carriers, vec![0x100]);
    assert_eq!(prog.dedicated_pcr_pid(), None);

    let (st, msgs) = structure_of("ts_pcr_pid");
    assert!(msgs.is_empty(), "{msgs:?}");
    let prog = &st.programs[0];
    assert_eq!(prog.pcr_pid, Some(0x1FF));
    assert_eq!(prog.dedicated_pcr_pid(), Some(0x1FF));
    assert!(prog.streams.iter().all(|s| !s.carries_pcr));
    // Les PCR seuls sont croissants, au plus 30 ms d'écart.
    let pcrs = lone_pcrs("ts_pcr_pid", 0x1FF);
    assert!(pcrs.len() >= 50, "{} PCR seuls", pcrs.len());
    assert!(pcrs.windows(2).all(|w| w[0] < w[1]));
    let max_gap = pcrs.windows(2).map(|w| w[1] - w[0]).max().unwrap();
    assert!(
        max_gap <= 27_000_000 * 30 / 1000,
        "écart max {max_gap} ticks"
    );
}

#[ma_trace::covers("STRUCT.TREE.03")]
#[test]
fn sdt_service_name_and_provider() {
    let (st, _) = structure_of("ts_ref");
    let svc = st.programs[0].service.clone().unwrap();
    assert_eq!(svc.service_id, 1);
    assert_eq!(svc.name, "MA Référence");
    assert_eq!(svc.provider, "Media Analyzer");

    // Flux synthétique sans SDT.
    let mut b = StructureBuilder::new(PacketFormat::Ts188);
    let mut sink = VecSink::default();
    let mut packets = psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0);
    packets.extend(psi_packets(
        0x1000,
        &pmt(1, 0, 0x100, &[], &[(0x1B, 0x100, &[])]),
        0,
    ));
    for (i, raw) in packets.iter().enumerate() {
        let packet = parse_packet(raw).unwrap();
        b.push(
            &ScannedPacket {
                offset: i as u64 * 188,
                index: i as u64,
                packet,
            },
            &mut sink,
        );
    }
    assert!(b.complete());
    assert_eq!(b.structure().programs[0].service, None);
}

#[ma_trace::covers("STRUCT.TREE.04")]
#[test]
fn unsupported_streams_are_generic() {
    let (st, msgs) = structure_of("ts_unsupported");
    assert!(msgs.is_empty(), "{msgs:?}");
    let by_pid = |pid: u16| {
        st.programs[0]
            .streams
            .iter()
            .find(|s| s.pid == pid)
            .unwrap()
            .clone()
    };
    let vc1 = by_pid(0x104);
    assert_eq!(
        (vc1.stream_type, vc1.kind, vc1.analysed),
        (0xEA, StreamKind::Video(None), false)
    );
    let ac4 = by_pid(0x105);
    assert_eq!(
        (ac4.stream_type, ac4.kind, ac4.analysed),
        (0x06, StreamKind::Audio(Some(AudioKind::Ac4)), false)
    );
    // Les flux de ts_ref restent identiques.
    assert_eq!(kinds(&st)[..5], kinds(&structure_of("ts_ref").0)[..]);
    assert!(by_pid(0x100).analysed);
}

#[ma_trace::covers("STRUCT.TREE.05")]
#[test]
fn mpts_has_three_programs() {
    let (st, msgs) = structure_of("mpts_3prog");
    assert!(msgs.is_empty(), "{msgs:?}");
    assert_eq!(st.programs.len(), 3);
    let numbers: Vec<u16> = st.programs.iter().map(|p| p.number).collect();
    assert_eq!(numbers, vec![1, 2, 3]);
    let names: Vec<String> = st
        .programs
        .iter()
        .map(|p| p.service.clone().unwrap().name)
        .collect();
    assert_eq!(names, vec!["P1", "P2", "P3"]);
    let pmt_pids: BTreeSet<u16> = st.programs.iter().map(|p| p.pmt_pid).collect();
    assert_eq!(pmt_pids.len(), 3);
    let mut all_pids = BTreeSet::new();
    for p in &st.programs {
        assert_eq!(p.streams.len(), 1, "programme {}", p.number);
        let v = &p.streams[0];
        assert_eq!(v.kind, StreamKind::Video(Some(Codec::H264)));
        assert!(v.carries_pcr);
        assert!(all_pids.insert(v.pid), "PID {:#x} partagé", v.pid);
    }
}

#[ma_trace::covers("STRUCT.OPEN.02")]
#[test]
fn tts_tree_equals_ts_tree() {
    let (mut tts, m1) = structure_of("tts_h264");
    let (ts, m2) = structure_of("h264_720p_closed");
    assert!(m1.is_empty() && m2.is_empty());
    assert_eq!(tts.format, PacketFormat::Tts192);
    assert_eq!(ts.format, PacketFormat::Ts188);
    tts.format = PacketFormat::Ts188;
    assert_eq!(tts, ts);
}

/// `stream_type` de chaque composant d'une PMT, d'après `tstables` (`TSDuck`).
fn tsduck_stream_types(path: &std::path::Path, pmt_pid: u16) -> Vec<(u16, u8)> {
    let out = Command::new("tstables")
        .args([
            "--pid",
            &pmt_pid.to_string(),
            "--tid",
            "2",
            "--max-tables",
            "1",
            "--xml-output",
            "-",
        ])
        .arg(path)
        .output()
        .expect("tstables (TSDuck) absent : voir BUILD.md §4");
    assert!(out.status.success(), "tstables a échoué");
    let xml = String::from_utf8_lossy(&out.stdout).into_owned();
    let attr = |line: &str, key: &str| -> u32 {
        let at = line.find(&format!("{key}=\"0x")).unwrap() + key.len() + 4;
        let hex: String = line[at..]
            .chars()
            .take_while(char::is_ascii_hexdigit)
            .collect();
        u32::from_str_radix(&hex, 16).unwrap()
    };
    xml.lines()
        .filter(|l| l.contains("<component "))
        .map(|l| {
            (
                attr(l, "elementary_PID") as u16,
                attr(l, "stream_type") as u8,
            )
        })
        .collect()
}

#[test]
fn structure_matches_tsduck() {
    for name in ["ts_ref", "mpts_3prog"] {
        let path = corpus_file(name);
        let (st, _) = structure_of(name);
        let v = tsduck_analyze(&path);
        let services = v["services"].as_array().unwrap();
        assert_eq!(services.len(), st.programs.len(), "{name}");
        for p in &st.programs {
            let svc = services
                .iter()
                .find(|s| s["id"].as_u64() == Some(u64::from(p.number)))
                .unwrap_or_else(|| panic!("{name} : service {} absent de TSDuck", p.number));
            let ours = p.service.clone().unwrap();
            assert_eq!(svc["name"].as_str(), Some(ours.name.as_str()), "{name}");
            assert_eq!(
                svc["provider"].as_str(),
                Some(ours.provider.as_str()),
                "{name}"
            );
            assert_eq!(
                svc["pmt-pid"].as_u64(),
                Some(u64::from(p.pmt_pid)),
                "{name}"
            );
            assert_eq!(svc["pcr-pid"].as_u64(), p.pcr_pid.map(u64::from), "{name}");
            // TSDuck liste le PID de PMT et tous les composants du service.
            let theirs: BTreeSet<u64> = svc["pids"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(serde_json::Value::as_u64)
                .collect();
            let mut mine: BTreeSet<u64> = p.streams.iter().map(|s| u64::from(s.pid)).collect();
            mine.insert(u64::from(p.pmt_pid));
            assert_eq!(theirs, mine, "{name} programme {}", p.number);
            let types = tsduck_stream_types(&path, p.pmt_pid);
            let ours_types: Vec<(u16, u8)> =
                p.streams.iter().map(|s| (s.pid, s.stream_type)).collect();
            assert_eq!(types, ours_types, "{name} programme {}", p.number);
        }
    }
}

/// Les huit flux de `ts_tracks` et `ts_tracks_wrap`.
fn tracks_kinds() -> Vec<(u16, StreamKind)> {
    vec![
        (0x100, StreamKind::Video(Some(Codec::H264))),
        (0x101, StreamKind::Audio(Some(AudioKind::Mpeg))),
        (0x102, StreamKind::Audio(Some(AudioKind::Ac3))),
        (0x103, StreamKind::Audio(Some(AudioKind::AacLatm))),
        (0x104, StreamKind::Subtitles),
        (0x105, StreamKind::Teletext),
        (0x1F4, StreamKind::Scte35),
        (0x106, StreamKind::Data),
    ]
}

#[test]
fn tracks_wrap_file_declares_its_streams_and_wraps_every_track() {
    const MINUTE: u64 = 60 * 90_000;
    let (st, msgs) = structure_of("ts_tracks_wrap");
    assert!(msgs.is_empty(), "{msgs:?}");
    assert_eq!(kinds(&st), tracks_kinds());
    let units = pusi_units("ts_tracks_wrap");
    for pid in [0x100u16, 0x101, 0x102, 0x103] {
        let pts: Vec<u64> = units
            .iter()
            .filter(|u| u.0 == pid)
            .filter_map(|u| ma_ts::parse_pes_header(&u.1).ok()?.pts)
            .collect();
        // Franchissement : un PTS dans la dernière minute avant 2^33, un dans la première après.
        assert!(
            pts.iter().any(|&t| t > (1 << 33) - MINUTE) && pts.iter().any(|&t| t < MINUTE),
            "PID {pid:#x} : le PTS ne franchit pas 2^33"
        );
    }
}

#[test]
fn mpts_tracks_has_three_programs_of_video_and_audio() {
    let (st, msgs) = structure_of("mpts_tracks");
    assert!(msgs.is_empty(), "{msgs:?}");
    assert_eq!(st.programs.len(), 3);
    for (k, p) in st.programs.iter().enumerate() {
        assert_eq!(usize::from(p.number), k + 1);
        let got: Vec<StreamKind> = p.streams.iter().map(|s| s.kind).collect();
        assert_eq!(
            got,
            vec![
                StreamKind::Video(Some(Codec::H264)),
                StreamKind::Audio(Some(AudioKind::Mpeg))
            ],
            "P{}",
            k + 1
        );
        assert_eq!(
            p.service.as_ref().map(|s| s.name.as_str()),
            Some(format!("P{}", k + 1).as_str())
        );
    }
}

#[test]
fn tracks_file_declares_its_streams() {
    let (st, msgs) = structure_of("ts_tracks");
    assert!(msgs.is_empty(), "{msgs:?}");
    assert_eq!(st.programs.len(), 1);
    assert_eq!(
        kinds(&st),
        vec![
            (0x100, StreamKind::Video(Some(Codec::H264))),
            (0x101, StreamKind::Audio(Some(AudioKind::Mpeg))),
            (0x102, StreamKind::Audio(Some(AudioKind::Ac3))),
            (0x103, StreamKind::Audio(Some(AudioKind::AacLatm))),
            (0x104, StreamKind::Subtitles),
            (0x105, StreamKind::Teletext),
            (0x1F4, StreamKind::Scte35),
            (0x106, StreamKind::Data),
        ]
    );
}

/// Débuts d'unités (PUSI) par PID de `name` : (PID, charge utile du paquet).
fn pusi_units(name: &str) -> Vec<(u16, Vec<u8>)> {
    let (src, format, start) = probe(&corpus_file(name)).unwrap();
    let mut sink = VecSink::default();
    let mut sc = PacketScanner::new(&src, format, start, None);
    let mut out = Vec::new();
    while let Some(p) = sc.next(&mut sink).unwrap() {
        if p.packet.header.pusi {
            out.push((p.packet.header.pid, p.packet.payload.to_vec()));
        }
    }
    out
}

#[test]
fn tracks_file_carries_its_added_units() {
    let units = pusi_units("ts_tracks");
    let of =
        |pid: u16| -> Vec<&Vec<u8>> { units.iter().filter(|u| u.0 == pid).map(|u| &u.1).collect() };
    // PTS de présentation de la vidéo (ordre de présentation).
    let mut video: Vec<u64> = of(0x100)
        .iter()
        .filter_map(|p| ma_ts::parse_pes_header(p).ok()?.pts)
        .collect();
    video.sort_unstable();
    assert_eq!(video.len(), 100);
    // Sous-titres DVB : 4 PES, PTS des images 10, 35, 60, 85, `end_of_display_set`.
    let subs = of(0x104);
    assert_eq!(subs.len(), 4);
    for (p, frame) in subs.iter().zip([10, 35, 60, 85]) {
        let h = ma_ts::parse_pes_header(p).unwrap();
        assert_eq!(h.stream_id, 0xBD);
        assert_eq!(h.pts, Some(video[frame]), "image {frame}");
        assert_eq!(
            &p[h.header_len..h.header_len + 4],
            &[0x20, 0x00, 0x0F, 0x80]
        );
    }
    // Teletext : un PES horodaté à l'image 50, un sans PTS ; en-tête de 45 octets.
    let tt = of(0x105);
    assert_eq!(tt.len(), 2);
    let (a, b) = (
        ma_ts::parse_pes_header(tt[0]).unwrap(),
        ma_ts::parse_pes_header(tt[1]).unwrap(),
    );
    assert_eq!((a.header_len, b.header_len), (45, 45));
    assert_eq!(a.pts, Some(video[50]));
    assert_eq!(b.pts, None);
    assert_eq!(tt[0][45], 0x10);
    // SCTE-35 : une section `splice_null` par seconde (4 s de contenu).
    let scte = of(0x1F4);
    assert!((3..=5).contains(&scte.len()), "{} sections", scte.len());
    assert!(scte.iter().all(|p| p[0] == 0 && p[1] == 0xFC));
    // Section privée.
    let private = of(0x106);
    assert_eq!(private.len(), 1);
    assert_eq!(&private[0][..8], &[0, 0x80, 0x30, 0x04, b'M', b'A', 0, 1]);
}
