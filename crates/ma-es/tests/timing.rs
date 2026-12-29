//! Valeurs de timing d'une access unit (`au_timing`), comparées à `trace_headers` et à des octets
//! construits.

use ma_bits::{BitWriter, escape};
use ma_core::{Codec, ParamKind};
use ma_es::{
    AuTiming, BufferWalker, BufferingPeriod, ContainerHdr, InitialDelay, RefsWalker, StoredParam,
    au_timing, au_timings, framer, param_set_ids, units, video_facts,
};
use ma_testkit::hevc::{self, HevcClock};
use ma_testkit::{TraceUnit, corpus_file, ffmpeg_es, trace_headers};
use proptest::prelude::*;

/// Access units d'un flux élémentaire, dans l'ordre de décodage.
fn cut(codec: Codec, es: &[u8]) -> Vec<&[u8]> {
    let mut f = framer(codec);
    let mut out = Vec::new();
    f.push(es, &mut out);
    f.finish(&mut out);
    let at = |v: u64| usize::try_from(v).unwrap();
    out.iter().map(|b| &es[at(b.start)..at(b.end)]).collect()
}

/// Jeux de paramètres que portent les octets `es`, dans l'ordre de leur réception.
fn sets(codec: Codec, es: &[u8]) -> Vec<StoredParam<'_>> {
    let all: Vec<&[u8]> = units(codec, es).map(|(_, u)| u).collect();
    param_set_ids(codec, &all)
        .into_iter()
        .zip(&all)
        .zip(0..)
        .filter_map(|((id, bytes), serial)| {
            let (kind, id) = id?;
            Some(StoredParam {
                kind,
                id,
                serial,
                dep: None,
                decode_idx: 0,
                offset: 0,
                bytes,
            })
        })
        .collect()
}

/// Valeurs lues par `trace_headers`, une entrée par `pic_timing` : champs de la mise en buffer qui
/// la précède (nom sans indice), délais de retrait et de sortie.
struct Traced {
    buffering: Vec<(String, u32)>,
    removal: u32,
    output: u32,
}

fn traced(trace: &[TraceUnit], removal: &str, output: &str) -> Vec<Traced> {
    let mut out = Vec::new();
    let mut buffering = Vec::new();
    let mut last = 0;
    for f in trace.iter().flat_map(|u| &u.fields) {
        let name = f.name.split('[').next().unwrap_or_default();
        let value = u32::try_from(f.value).unwrap_or(u32::MAX);
        if name.contains("initial_cpb_removal") && !name.ends_with("length_minus1")
            || ["concatenation_flag", "cpb_delay_offset", "dpb_delay_offset"].contains(&name)
            || name == "au_cpb_removal_delay_delta_minus1"
        {
            buffering.push((name.to_owned(), value));
        } else if name == removal {
            last = value;
        } else if name == output {
            out.push(Traced {
                buffering: std::mem::take(&mut buffering),
                removal: last,
                output: value,
            });
        }
    }
    out
}

/// Mise en buffer attendue d'après les champs lus.
fn buffering(hevc: bool, fields: &[(String, u32)]) -> Option<BufferingPeriod> {
    if fields.is_empty() {
        return None;
    }
    let all = |name: &'static str| fields.iter().filter(move |f| f.0 == name).map(|f| f.1);
    let one = |name: &'static str| all(name).next();
    let pairs = |delay: &'static str, offset: &'static str| {
        all(delay)
            .zip(all(offset))
            .map(|(delay, offset)| InitialDelay { delay, offset })
            .collect::<Vec<_>>()
    };
    let (delay, offset) = if hevc {
        (
            "nal_initial_cpb_removal_delay",
            "nal_initial_cpb_removal_offset",
        )
    } else {
        (
            "initial_cpb_removal_delay",
            "initial_cpb_removal_delay_offset",
        )
    };
    Some(BufferingPeriod {
        nal: pairs(delay, offset),
        vcl: pairs(
            "vcl_initial_cpb_removal_delay",
            "vcl_initial_cpb_removal_offset",
        ),
        concatenation: one("concatenation_flag") == Some(1),
        cpb_removal_delay_delta: one("au_cpb_removal_delay_delta_minus1").map(|v| v + 1),
        cpb_delay_offset: one("cpb_delay_offset").unwrap_or(0),
        dpb_delay_offset: one("dpb_delay_offset").unwrap_or(0),
        ..BufferingPeriod::default()
    })
}

#[ma_trace::covers("SYN.SEI.04")]
#[test]
fn au_timing_matches_trace_headers() {
    for name in ["h264_hrd_cbr", "h264_hrd_vbr", "hevc_hrd_vbr"] {
        let hevc = name.starts_with("hevc");
        let (codec, removal, output, plus) = if hevc {
            let names = ("au_cpb_removal_delay_minus1", "pic_dpb_output_delay");
            (Codec::Hevc, names.0, names.1, 1)
        } else {
            (Codec::H264, "cpb_removal_delay", "dpb_output_delay", 0)
        };
        let mut trace = trace_headers(&corpus_file(name));
        trace.retain(|u| !u.extradata);
        let want = traced(&trace, removal, output);
        let es = ffmpeg_es(&corpus_file(name));
        let params = sets(codec, &es);
        let aus = cut(codec, &es);
        assert_eq!(aus.len(), want.len(), "{name}");
        assert!(want.iter().any(|w| !w.buffering.is_empty()), "{name}");
        let mut total = 0;
        for (i, (au, want)) in aus.iter().zip(&want).enumerate() {
            let t = au_timing(codec, &params, au).unwrap();
            assert_eq!(t.buffering, buffering(hevc, &want.buffering), "{name}, {i}");
            assert_eq!(
                t.cpb_removal_delay,
                Some(want.removal + plus),
                "{name}, {i}"
            );
            assert_eq!(t.dpb_output_delay, Some(want.output), "{name}, {i}");
            assert_eq!((t.vbv_delay, t.unreadable), (None, false), "{name}, {i}");
            // Type I : unités VCL et de remplissage, sans code de début ni zéros de fin.
            let vcl: usize = units(codec, au)
                .filter(|(_, u)| match codec {
                    Codec::Hevc => matches!(u[0] >> 1, 0..=31 | 38),
                    _ => matches!(u[0] & 0x1F, 1..=5 | 12),
                })
                .map(|(_, u)| u.len())
                .sum();
            assert_eq!(t.vcl_bytes as usize, vcl, "{name}, {i}");
            assert_eq!(t.nal_bytes as usize, au.len(), "{name}, {i}");
            total += t.nal_bytes as usize;
        }
        assert_eq!(total, es.len(), "{name}");
    }
}

/// MPEG-2 : `vbv_delay` de chaque image, 0xFFFF compris.
#[ma_trace::covers("SYN.SEI.04")]
/// Bloc de séquence MPEG-2 tel que l'index le garde : `first`, une unité d'`au`, et ses extensions.
fn sequence_block<'a>(au: &'a [u8], first: &'a [u8]) -> &'a [u8] {
    let start = first.as_ptr() as usize - au.as_ptr() as usize;
    let next = units(Codec::Mpeg2, au).find(|(at, u)| *at > start && !matches!(u[0], 0xB5 | 0xB2));
    &au[start..next.map_or(au.len(), |(at, _)| at - 3)]
}

/// Un seul contexte pour tout le flux rend les mêmes valeurs qu'un contexte neuf par image, et les faits
/// de la fiche ; le parcours des références se reprend à toute image.
#[test]
fn one_walk_equals_a_fresh_context_per_picture() {
    for name in [
        "h264_hrd_cbr",
        "hevc_hrd_vbr",
        "h264_1080i_mbaff",
        "h264_720p_recovery",
        "hevc_720p_open_gop",
        "mpeg2_576i_closed",
        "mpeg2_576i_open",
        "h264_size_change",
    ] {
        let codec = match name.as_bytes() {
            [b'h', b'e', ..] => Codec::Hevc,
            [b'm', ..] => Codec::Mpeg2,
            _ => Codec::H264,
        };
        let path = corpus_file(name);
        let es = if name == "h264_size_change" {
            std::fs::read(path).unwrap()
        } else {
            ffmpeg_es(&path)
        };
        let mut before = Vec::new();
        let mut walk = BufferWalker::new(codec, &[]);
        let mut refs = RefsWalker::new(codec, &[]);
        let mut seen = Vec::new();
        for (n, au) in cut(codec, &es).into_iter().enumerate() {
            let want = au_timings(codec, &before, au);
            let got = walk.next(au);
            let timings = |e: &ma_es::BufferEntry| -> Vec<_> {
                e.pictures.iter().map(|p| p.timing.clone()).collect()
            };
            assert_eq!(got.as_ref().map(timings), want, "{name}, {n}");
            let got = got.unwrap();
            let facts = video_facts(codec, &before, au, &ContainerHdr::default()).unwrap();
            let f = &got.decl.facts;
            assert_eq!(
                (&f.seq, f.profile, f.level, &f.bit_rate, f.references),
                (
                    &facts.seq,
                    facts.profile,
                    facts.level,
                    &facts.bit_rate,
                    facts.references
                )
            );
            if codec != Codec::Mpeg2 {
                assert_eq!(got.pictures[0].pic_struct, facts.pic_struct, "{name}, {n}");
            }
            if !seen
                .last()
                .is_some_and(|d| std::sync::Arc::ptr_eq(d, &got.decl))
            {
                seen.push(got.decl);
            }
            if let Some(w) = &mut refs {
                let mut again = RefsWalker::resume(codec, &before, &w.save()).unwrap();
                let one = w.next(au);
                assert_eq!(again.next(au), one, "{name}, {n}");
                assert_eq!(again.save(), w.save(), "{name}, {n}");
            }
            for mut p in sets(codec, au) {
                p.serial = before.len().try_into().unwrap();
                if codec == Codec::Mpeg2 {
                    p.bytes = sequence_block(au, p.bytes);
                }
                before.push(p);
            }
        }
        let size_changes = if name == "h264_size_change" { 2 } else { 1 };
        assert_eq!(seen.len(), size_changes, "{name}");
        assert_eq!(seen[0].hrd.is_some(), name.contains("_hrd_"), "{name}");
        // HEVC : l'horloge n'est lue qu'avec un HRD.
        let clock = codec == Codec::H264 || seen[0].hrd.is_some();
        assert_eq!(seen[0].tick.is_some(), clock, "{name}");
    }
}

#[test]
fn vbv_delay_matches_trace_headers() {
    for name in ["mpeg2_vbv_cbr", "mpeg2_vbv_vbr"] {
        let mut trace = trace_headers(&corpus_file(name));
        trace.retain(|u| !u.extradata);
        let want: Vec<_> = trace
            .iter()
            .flat_map(|u| &u.fields)
            .filter(|f| f.name == "vbv_delay")
            .map(|f| u16::try_from(f.value).ok())
            .collect();
        let es = ffmpeg_es(&corpus_file(name));
        // Bloc de séquence : en-tête et extension.
        let start = units(Codec::Mpeg2, &es).next().unwrap().0;
        let end = units(Codec::Mpeg2, &es).nth(2).unwrap().0 - 3;
        assert_eq!(es[start], 0xB3);
        let params = [StoredParam {
            kind: ParamKind::Mpeg2Sequence,
            id: 0,
            serial: 0,
            dep: None,
            decode_idx: 0,
            offset: 0,
            bytes: &es[start..end],
        }];
        let got: Vec<_> = cut(Codec::Mpeg2, &es)
            .iter()
            .map(|au| {
                let t = au_timing(Codec::Mpeg2, &params, au).unwrap();
                // Fin du code de début d'image, et cadence tirée des extensions.
                assert!(au[..t.header_bytes as usize].ends_with(&[0, 0, 1, 0]));
                let c = t.cadence.unwrap();
                assert_eq!((c.gop, c.progressive), (au.contains(&0xB8) && c.gop, true));
                t.vbv_delay
            })
            .collect();
        assert_eq!(got, want, "{name}");
        assert!(!got.is_empty(), "{name}");
        // Deux images dans une entrée (paire de champs) : chacune garde ses valeurs.
        let aus = cut(Codec::Mpeg2, &es);
        for pair in aus.windows(2).take(30) {
            let each = pair.iter().map(|au| au_timing(Codec::Mpeg2, &params, au));
            let both = au_timings(Codec::Mpeg2, &params, &pair.concat());
            assert_eq!(both, each.collect(), "{name}");
        }
    }
}

/// Octets de type I comptés à la main : 1re tranche du corpus coupée à 40 octets, puis des unités
/// construites ; aucun code de début, aucun zéro de fin.
#[test]
fn vcl_bytes_counted_by_hand() {
    // Codec, fichier, unités ajoutées, total attendu.
    let cases: [(Codec, &str, &[&[u8]], u32); 3] = [
        // Tranche (3 octets), remplissage (5) ; SEI, fin de séquence : hors du compte.
        (
            Codec::H264,
            "h264_hrd_cbr",
            &[
                &[0x01, 0x40, 0x80],
                &[0x0C, 0xFF, 0xFF, 0xFF, 0x80],
                &[0x06, 0x05, 0x00, 0x80],
                &[0x0A],
            ],
            48,
        ),
        // Tranche (4), remplissage (6) ; SEI suffixe, tranche et remplissage du calque 1 : hors du
        // compte.
        (
            Codec::Hevc,
            "hevc_hrd_vbr",
            &[
                &[0x02, 0x01, 0x40, 0x80],
                &[0x4C, 0x01, 0xFF, 0xFF, 0xFF, 0x80],
                &[0x50, 0x01, 0x05, 0x00, 0x80],
                &[0x02, 0x09, 0x40, 0x80],
                &[0x4C, 0x09, 0xFF, 0x80],
            ],
            50,
        ),
        // Deux tranches (6 et 4) ; données utilisateur : hors du compte.
        (
            Codec::Mpeg2,
            "mpeg2_vbv_cbr",
            &[
                &[0x02, 0x11, 0x22, 0x33, 0x44, 0x55],
                &[0x03, 0x11, 0x22, 0x33],
                &[0xB2, 0x41, 0x42],
            ],
            50,
        ),
    ];
    for (codec, name, added, want) in cases {
        let es = ffmpeg_es(&corpus_file(name));
        let slice = |u: &[u8]| match codec {
            Codec::H264 => matches!(u[0] & 0x1F, 1 | 5),
            Codec::Hevc => u[0] >> 1 < 32,
            Codec::Mpeg2 => (0x01..=0xAF).contains(&u[0]),
        };
        let at = units(codec, &es).find(|(_, u)| slice(u)).unwrap().0;
        // Jeux et en-têtes d'avant la tranche, code de début de celle-ci compris.
        let mut au = es[..at + 40].to_vec();
        *au.last_mut().unwrap() = 0xFF;
        for unit in added {
            au.extend([0, 0, 1]);
            au.extend(*unit);
        }
        let t = au_timing(codec, &[], &au).unwrap();
        assert_eq!(t.vcl_bytes, want, "{name}");
        assert_eq!(t.nal_bytes as usize, au.len(), "{name}");
    }
}

// ------------------------------------------------------------------ octets construits

fn nal(header: u8, w: BitWriter) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1, header];
    v.extend(escape(&w.finish()));
    v
}

/// SPS Main entrelacé, tick de 1/50 s, HRD NAL d'un CPB aux longueurs de 24 bits ; PPS 0.
fn field_sets() -> Vec<u8> {
    field_sets_of(0)
}

fn field_sets_of(cpb_cnt_minus1: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 77);
    w.u(8, 0);
    w.u(8, 40);
    w.ue(0);
    w.ue(0); // log2_max_frame_num_minus4
    w.ue(2); // pic_order_cnt_type
    w.ue(1);
    w.u(1, 0);
    w.ue(79);
    w.ue(22);
    w.u(1, 0); // frame_mbs_only_flag
    w.u(1, 0);
    w.u(1, 1);
    w.u(1, 0);
    w.u(1, 1); // vui_parameters_present_flag
    w.u(4, 0);
    w.u(1, 1); // timing_info_present_flag
    w.u(32, 1);
    w.u(32, 50);
    w.u(1, 1);
    w.u(1, 1); // nal_hrd_parameters_present_flag
    w.ue(cpb_cnt_minus1);
    w.u(8, 0);
    w.ue(999);
    w.ue(999);
    w.u(1, 0);
    w.u(5, 23);
    w.u(5, 23);
    w.u(5, 23);
    w.u(5, 0);
    w.u(1, 0); // vcl_hrd_parameters_present_flag
    w.u(1, 0); // low_delay_hrd_flag
    w.u(1, 0);
    w.u(1, 0);
    let mut pps = BitWriter::new();
    pps.ue(0);
    pps.ue(0);
    pps.u(2, 0);
    pps.ue(0);
    pps.ue(0);
    pps.ue(0);
    pps.u(3, 0);
    pps.se(0);
    pps.se(0);
    pps.se(0);
    pps.u(3, 0);
    [nal(0x67, w), nal(0x68, pps)].concat()
}

/// `pic_timing` : délais de retrait et de sortie.
fn pic_timing(removal: u64, output: u64) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 1);
    w.u(8, 6);
    w.u(24, removal);
    w.u(24, output);
    nal(0x06, w)
}

fn field(bottom: bool, first_mb: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(first_mb);
    w.ue(7);
    w.ue(0);
    w.u(4, 0);
    w.u(1, 1);
    w.u(1, u64::from(bottom));
    w.u(24, 0x5A_5A5A);
    nal(0x41, w)
}

fn delays(t: &AuTiming) -> (Option<u32>, Option<u32>) {
    (t.cpb_removal_delay, t.dpb_output_delay)
}

/// SPS coupé n'importe où avant la fin de son HRD : le HRD est illisible, pas absent. Le débit du niveau,
/// pris à sa place, accuserait à tort.
#[test]
fn a_cut_sps_never_hides_its_hrd() {
    for (codec, name) in [(Codec::H264, "h264_hrd_cbr"), (Codec::Hevc, "hevc_hrd_vbr")] {
        let is_sps = |u: &&[u8]| match codec {
            Codec::Hevc => (u[0] >> 1) & 0x3F == 33,
            _ => u[0] & 0x1F == 7,
        };
        let es = ffmpeg_es(&corpus_file(name));
        let au = cut(codec, &es)[0];
        let whole: Vec<_> = units(codec, au).map(|(_, u)| u).collect();
        let at = whole.iter().position(is_sps).unwrap();
        let decl = |len: usize| {
            let mut entry = Vec::new();
            for (n, u) in whole.iter().enumerate() {
                entry.extend([0, 0, 0, 1]);
                entry.extend(if n == at { &u[..len] } else { u });
            }
            BufferWalker::new(codec, &[]).next(&entry).map(|e| e.decl)
        };
        let full = decl(whole[at].len()).unwrap();
        assert!(full.hrd.is_some() && !full.hrd_unreadable, "{name}");
        let mut cut_before = 0;
        for d in (1..whole[at].len()).filter_map(decl) {
            assert!(d.hrd.is_some() || d.hrd_unreadable, "{name}");
            cut_before += u32::from(d.facts.bit_rate.is_none());
        }
        assert!(cut_before > 3, "{name}, {cut_before}");
    }
}

/// SPS sans VUI, dont manque le seul octet du bit d'arrêt : il n'a pas de HRD, et cela se sait.
#[test]
fn an_sps_without_vui_has_no_hrd_even_without_its_stop_bit() {
    let decl = |codec, entry: &[u8]| BufferWalker::new(codec, &[]).next(entry).unwrap().decl;
    // Les champs finissent sur un octet : le dernier ne porte que `rbsp_trailing_bits`.
    let stop = |sps: &[u8]| assert_eq!(sps.last(), Some(&0x80));
    let hevc = |cut: usize| {
        let au = hevc::picture(None, None);
        let sps = hevc::sps(None);
        stop(&sps);
        let at = au.windows(sps.len()).position(|w| w == sps).unwrap() + sps.len();
        [&au[..at - cut], &au[at..]].concat()
    };
    let mut w = BitWriter::new();
    w.u(24, 0x4D_00_28);
    for v in [0, 3, 2, 1] {
        w.ue(v);
    }
    w.u(1, 0);
    w.ue(7);
    w.ue(7);
    w.u(5, 0b00100); // trames permises, inférence directe, ni rognage, ni VUI
    let sps = nal(0x67, w);
    stop(&sps);
    let mut pps = BitWriter::new();
    pps.ue(0);
    pps.ue(0);
    pps.u(2, 0);
    for _ in 0..3 {
        pps.ue(0);
    }
    pps.u(3, 0);
    for _ in 0..3 {
        pps.se(0);
    }
    pps.u(3, 0);
    let pps = nal(0x68, pps);
    let mut slice = BitWriter::new();
    slice.ue(0);
    slice.ue(7);
    slice.ue(0);
    slice.u(8, 0); // frame_num, field_pic_flag
    slice.ue(0);
    slice.u(2, 0);
    slice.se(0);
    slice.u(16, 0xA5A5);
    let slice = nal(0x65, slice);
    let h264 = |cut: usize| [&sps[..sps.len() - cut], &pps, &slice].concat();
    for cut in [0, 1] {
        for d in [decl(Codec::Hevc, &hevc(cut)), decl(Codec::H264, &h264(cut))] {
            assert!(d.hrd.is_none() && !d.hrd_unreadable, "{cut} {d:#?}");
        }
    }
}

/// Reprise après une image dont le `pic_struct` donne la cadence, devant une image qui n'en a pas de lisible.
#[test]
fn a_resumed_walk_keeps_the_last_pic_struct() {
    let clock = Some(HevcClock {
        fixed: true,
        pic_struct: true,
    });
    let (first, second) = (hevc::picture(clock, Some(3)), hevc::picture(clock, None));
    let mut walk = BufferWalker::new(Codec::Hevc, &[]);
    let rate = |w: &mut BufferWalker, au: &[u8]| {
        let e = w.next(au).unwrap();
        (e.decl.facts.seq.frame_rate, e.decl.timing.frame_rate)
    };
    let known = rate(&mut walk, &first);
    assert_eq!(known.0.map(|r| (r.num, r.den)), Some((25, 1)));
    assert_eq!(known.0, known.1);
    let mut again = BufferWalker::new(Codec::Hevc, &sets(Codec::Hevc, &first));
    again.resume_shown(walk.shown());
    assert_eq!(rate(&mut walk, &second), known);
    assert_eq!(rate(&mut again, &second), known);
}

/// `cpb_cnt_minus1` hors bornes : la lecture s'arrête, le HRD est là.
#[test]
fn an_impossible_cpb_count_is_an_unreadable_hrd() {
    let entry = |count| [field_sets_of(count), field(false, 0)].concat();
    let decl = |count| {
        let mut w = BufferWalker::new(Codec::H264, &[]);
        w.next(&entry(count)).unwrap().decl
    };
    assert!(decl(0).hrd.is_some() && !decl(0).hrd_unreadable);
    assert!(decl(32).hrd.is_none() && decl(32).hrd_unreadable);
}

/// Entrée d'index faite de deux trames : deux access units, chacune avec ses délais et sa taille.
#[test]
fn field_pair_is_two_access_units() {
    let head = field_sets();
    let params = sets(Codec::H264, &head);
    let top = [pic_timing(2, 3), field(false, 0), field(false, 9)].concat();
    let bottom = [pic_timing(4, 5), field(true, 0), field(true, 9)].concat();
    let pair = [top.clone(), bottom.clone()].concat();
    let got = au_timings(Codec::H264, &params, &pair).unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(delays(&got[0]), (Some(2), Some(3)));
    assert_eq!(delays(&got[1]), (Some(4), Some(5)));
    let size = |t: &AuTiming| t.nal_bytes as usize;
    assert_eq!((size(&got[0]), size(&got[1])), (top.len(), bottom.len()));
    assert_eq!(got[0].vcl_bytes, got[1].vcl_bytes);
    // Une seule image : la même chose, dite seule. Une paire n'est pas une access unit.
    let one = au_timing(Codec::H264, &params, &top).unwrap();
    assert_eq!(one, got[0]);
    assert_eq!(au_timing(Codec::H264, &params, &pair), None);
    // Trame du bas sans SEI devant elle : la parité la sépare.
    let bare = [top.clone(), field(true, 0)].concat();
    let got = au_timings(Codec::H264, &params, &bare).unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(delays(&got[1]), (None, None));
    assert_eq!(size(&got[0]), top.len());
    // SEI illisible, SPS perdu.
    let mut cut_sei = vec![0, 0, 0, 1, 0x06, 1, 2, 0x11, 0x11, 0x80];
    cut_sei.extend(field(false, 0));
    let t = au_timing(Codec::H264, &params, &cut_sei).unwrap();
    assert_eq!((delays(&t), t.unreadable), ((None, None), true));
    assert_eq!(au_timing(Codec::H264, &params[1..], &top), None);
    assert_eq!(au_timing(Codec::H264, &params, &[]), None);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]
    /// Entrées hostiles : aucune panique, deux images au plus, tailles qui couvrent l'entrée.
    #[test]
    fn hostile_entries_never_panic(
        flips in proptest::collection::vec((any::<usize>(), any::<u8>()), 0..12),
        cut in any::<usize>(),
        codec in prop_oneof![Just(Codec::H264), Just(Codec::Hevc), Just(Codec::Mpeg2)],
        tail in proptest::collection::vec(prop_oneof![Just(0u8), Just(0), Just(1), any::<u8>()], 0..200),
    ) {
        let mut au = [field_sets(), pic_timing(2, 3), field(false, 0), pic_timing(4, 5), field(true, 0)].concat();
        for (at, v) in flips {
            let n = au.len();
            au[at % n] = v;
        }
        au.truncate(cut % (au.len() + 1));
        au.extend(tail);
        let head = field_sets();
        let params = sets(Codec::H264, &head);
        if let Some(got) = au_timings(codec, &params, &au) {
            prop_assert!((1..=2).contains(&got.len()));
            let sum: usize = got.iter().map(|t| t.nal_bytes as usize).sum();
            prop_assert_eq!(sum, au.len());
            prop_assert!(got.iter().all(|t| t.vcl_bytes <= t.nal_bytes));
        }
    }
}
