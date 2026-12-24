#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::type_complexity,
    clippy::similar_names,
    reason = "tests : table des champs de la norme, offsets de petits fichiers construits"
)]

use std::collections::BTreeSet;
use std::path::Path;

use super::*;
use crate::bmff::{
    self, BoxBuf, DefaultsIn, EmsgSpec, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec,
};

fn sel(s: &str) -> BoxSel {
    BoxSel::parse(s).unwrap()
}

fn set(at: &str, field: &str, value: i64) -> BoxEdit {
    BoxEdit::Set {
        at: sel(at),
        field: field.to_owned(),
        value,
    }
}

const STBL: &str = "moov/trak/mdia/minf/stbl";
const EMSG_SCHEME: &str = "urn:test";
const EMSG_VALUE: &str = "v1";

fn samples(n: u8, size: usize) -> Vec<SampleSpec> {
    (0..n)
        .map(|k| SampleSpec {
            data: vec![k; size],
            duration: 1000,
            cts: 0,
            sync: k % 2 == 0,
            entry: 1,
        })
        .collect()
}

fn emsg(version: u8, before_fragment: u32) -> EmsgSpec {
    EmsgSpec {
        version,
        scheme: EMSG_SCHEME.to_owned(),
        value: EMSG_VALUE.to_owned(),
        timescale: 1000,
        time: 0,
        duration: 0,
        id: 7,
        data: vec![1, 2, 3],
        before_fragment,
    }
}

/// fMP4 construit : vidéo `avc1` (`avcC`, `pasp`, `colr`, `btrt`) et audio `mp4a` (`esds`),
/// défauts dans le `tfhd`, `first_sample_flags`, `sidx`, `emsg` v0 et v1.
fn fragmented() -> Vec<u8> {
    let avc = SampleEntrySpec::With {
        inner: Box::new(SampleEntrySpec::Avc {
            config: vec![1, 0x64, 0, 0x1e, 0xff, 0xe0, 0],
            width: 640,
            height: 360,
        }),
        extra: vec![
            bmff::pasp_box(1, 1),
            bmff::colr_nclx_box(1, 1, 1, false),
            bmff::btrt_box(0, 2_000_000, 1_000_000),
        ],
    };
    let video = TrackSpec {
        track_id: 1,
        handler: *b"vide",
        timescale: 25_000,
        language: *b"und",
        entries: vec![avc],
        samples: samples(4, 30),
        edits: Vec::new(),
        length_size: 4,
    };
    let audio = TrackSpec {
        track_id: 2,
        handler: *b"soun",
        timescale: 48_000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Mp4a {
            esds: bmff::aac_esds(&[0x11, 0x90]),
            rate: 48_000,
            channels: 2,
            qt_version: 0,
        }],
        samples: samples(4, 20)
            .into_iter()
            .map(|s| SampleSpec { sync: true, ..s })
            .collect(),
        edits: Vec::new(),
        length_size: 4,
    };
    bmff::build(&Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6"])),
        movie_timescale: 1000,
        tracks: vec![video, audio],
        layout: Layout::Fragmented {
            samples_per_fragment: 2,
            sidx: true,
            styp: None,
            tfdt: true,
            one_track_per_fragment: false,
            defaults_in: DefaultsIn::Tfhd,
        },
        co64: false,
        stz2: false,
        emsg: vec![emsg(0, 0), emsg(1, 1)],
        pssh: Vec::new(),
    })
}

/// MP4 non fragmenté, `moov` en tête : une piste `hvc1`, `stss` (un échantillon sur deux).
fn moov_first_hevc() -> Vec<u8> {
    let mut config = vec![0u8; 23];
    config[0] = 1;
    let track = TrackSpec {
        track_id: 1,
        handler: *b"vide",
        timescale: 25_000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Hvc {
            config,
            width: 640,
            height: 360,
        }],
        samples: samples(12, 40),
        edits: Vec::new(),
        length_size: 4,
    };
    bmff::build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom"])),
        movie_timescale: 1000,
        tracks: vec![track],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

/// Boîtes de premier niveau en version 1 (et `mehd`, `tfdt` en version 0), corps nuls.
fn version_boxes() -> Vec<u8> {
    let mut out = Vec::new();
    for (kind, version, len) in [
        (*b"mvhd", 1, 108),
        (*b"tkhd", 1, 92),
        (*b"mdhd", 1, 28),
        (*b"mehd", 1, 8),
        (*b"mehd", 0, 4),
        (*b"tfdt", 0, 4),
    ] {
        let mut b = BoxBuf::full(kind, version, 0);
        b.zeros(len);
        out.extend(b.finish());
    }
    out
}

/// Début du corps de la 1re boîte au chemin `path` (types), d'après `bmff::find_boxes`.
fn body_of(b: &[u8], path: &[&[u8; 4]]) -> usize {
    let p: Vec<FourCc> = path.iter().map(|k| **k).collect();
    let (o, _) = bmff::find_boxes(b, &p)[0];
    o + if bmff::be32(b, o) == 1 { 16 } else { 8 }
}

fn path_of(s: &str) -> Vec<[u8; 4]> {
    s.split('/')
        .map(|x| x.as_bytes().try_into().unwrap())
        .collect()
}

/// Valeur de `bits` bits à partir du bit `shift` du mot de `bytes` octets à `at`.
fn read_bits(b: &[u8], at: usize, bytes: usize, shift: u32, bits: u32) -> u64 {
    let w = b[at..at + bytes]
        .iter()
        .fold(0u64, |a, x| (a << 8) | u64::from(*x));
    let mask = if bits == 64 {
        u64::MAX
    } else {
        (1 << bits) - 1
    };
    (w >> shift) & mask
}

#[test]
fn sel_parse_and_display() {
    let s = BoxSel::parse("moov/trak[1]/mdia/mdhd").unwrap();
    assert_eq!(
        s.0,
        [(*b"moov", 0), (*b"trak", 1), (*b"mdia", 0), (*b"mdhd", 0)]
    );
    assert_eq!(s.to_string(), "moov/trak[1]/mdia/mdhd");
    assert_eq!(sel("emsg[0]").to_string(), "emsg");
    assert_eq!(sel("moov/trak/mdia/minf/dinf/dref/url ").0[6].0, *b"url ");
    for bad in [
        "moov//x",
        "",
        "moov/tr",
        "moov/trak[x]",
        "moov/trak[1",
        "moov/",
    ] {
        assert_eq!(
            BoxSel::parse(bad),
            Err(BoxEditError::BadSelector(bad.to_owned())),
            "{bad}"
        );
    }
}

#[test]
fn set_named_fields_roundtrip() {
    let frag = fragmented();
    let hevc = moov_first_hevc();
    let vbox = version_boxes();
    let trak = "moov/trak/mdia/minf/stbl/stsd";
    let tfhd_flags = |b: &[u8]| -> u32 {
        let body = body_of(b, &path_of("moof/traf/tfhd").iter().collect::<Vec<_>>());
        bmff::be32(b, body) & 0xFF_FFFF
    };
    let tf = tfhd_flags(&frag);
    assert_eq!(tf & 0x3B, 0x38, "tfhd : défauts de durée, taille, drapeaux");
    let emsg0 = 4 + EMSG_SCHEME.len() + 1 + EMSG_VALUE.len() + 1;
    // (fichier, chemin, champ, offset dans le corps, octets, décalage, bits) selon la norme
    // (ISO/IEC 14496-12, 14496-15, 14496-1, 23009-1).
    let f = &frag[..];
    let h = &hevc[..];
    let v = &vbox[..];
    let avc1 = format!("{trak}/avc1");
    let mp4a = format!("{}/mp4a", trak.replacen("trak", "trak[1]", 1));
    let cases: Vec<(&[u8], String, &str, usize, usize, u32, u32)> = vec![
        (f, "moov/mvhd".into(), "version", 0, 1, 0, 8),
        (f, "moov/mvhd".into(), "flags", 0, 4, 0, 24),
        (f, "moov/mvhd".into(), "timescale", 12, 4, 0, 32),
        (f, "moov/mvhd".into(), "duration", 16, 4, 0, 32),
        (v, "mvhd".into(), "timescale", 20, 4, 0, 32),
        (v, "mvhd".into(), "duration", 24, 8, 0, 64),
        (f, "moov/trak/tkhd".into(), "version", 0, 1, 0, 8),
        (f, "moov/trak/tkhd".into(), "flags", 0, 4, 0, 24),
        (f, "moov/trak/tkhd".into(), "track_id", 12, 4, 0, 32),
        (f, "moov/trak/tkhd".into(), "duration", 20, 4, 0, 32),
        (f, "moov/trak/tkhd".into(), "width", 76, 4, 16, 16),
        (f, "moov/trak/tkhd".into(), "height", 80, 4, 16, 16),
        (v, "tkhd".into(), "track_id", 20, 4, 0, 32),
        (v, "tkhd".into(), "duration", 28, 8, 0, 64),
        (v, "tkhd".into(), "width", 88, 4, 16, 16),
        (v, "tkhd".into(), "height", 92, 4, 16, 16),
        (f, "moov/trak/mdia/mdhd".into(), "version", 0, 1, 0, 8),
        (f, "moov/trak/mdia/mdhd".into(), "flags", 0, 4, 0, 24),
        (f, "moov/trak/mdia/mdhd".into(), "timescale", 12, 4, 0, 32),
        (f, "moov/trak/mdia/mdhd".into(), "duration", 16, 4, 0, 32),
        (v, "mdhd".into(), "timescale", 20, 4, 0, 32),
        (v, "mdhd".into(), "duration", 24, 8, 0, 64),
        (v, "mehd".into(), "version", 0, 1, 0, 8),
        (v, "mehd".into(), "flags", 0, 4, 0, 24),
        (v, "mehd".into(), "fragment_duration", 4, 8, 0, 64),
        (v, "mehd[1]".into(), "fragment_duration", 4, 4, 0, 32),
        (f, avc1.clone(), "width", 24, 2, 0, 16),
        (f, avc1.clone(), "height", 26, 2, 0, 16),
        (h, format!("{trak}/hvc1"), "width", 24, 2, 0, 16),
        (h, format!("{trak}/hvc1"), "height", 26, 2, 0, 16),
        (f, format!("{avc1}/avcC"), "profile", 1, 1, 0, 8),
        (f, format!("{avc1}/avcC"), "compat", 2, 1, 0, 8),
        (f, format!("{avc1}/avcC"), "level", 3, 1, 0, 8),
        (h, format!("{trak}/hvc1/hvcC"), "profile_space", 1, 1, 6, 2),
        (h, format!("{trak}/hvc1/hvcC"), "tier", 1, 1, 5, 1),
        (h, format!("{trak}/hvc1/hvcC"), "profile", 1, 1, 0, 5),
        (h, format!("{trak}/hvc1/hvcC"), "compat", 2, 4, 0, 32),
        (h, format!("{trak}/hvc1/hvcC"), "level", 12, 1, 0, 8),
        (f, format!("{avc1}/pasp"), "h_spacing", 0, 4, 0, 32),
        (f, format!("{avc1}/pasp"), "v_spacing", 4, 4, 0, 32),
        (f, format!("{avc1}/colr"), "primaries", 4, 2, 0, 16),
        (f, format!("{avc1}/colr"), "transfer", 6, 2, 0, 16),
        (f, format!("{avc1}/colr"), "matrix", 8, 2, 0, 16),
        (f, format!("{avc1}/colr"), "full_range", 10, 1, 7, 1),
        (f, format!("{avc1}/btrt"), "buffer_size", 0, 4, 0, 32),
        (f, format!("{avc1}/btrt"), "max_bitrate", 4, 4, 0, 32),
        (f, format!("{avc1}/btrt"), "avg_bitrate", 8, 4, 0, 32),
        (f, format!("{mp4a}/esds"), "version", 0, 1, 0, 8),
        (f, format!("{mp4a}/esds"), "flags", 0, 4, 0, 24),
        // v/f, ES_Descriptor (tag, taille, ES_ID, drapeaux), DecoderConfigDescriptor (tag,
        // taille, objectTypeIndication, streamType, bufferSizeDB) : maxBitrate puis avgBitrate.
        (f, format!("{mp4a}/esds"), "max_bitrate", 16, 4, 0, 32),
        (f, format!("{mp4a}/esds"), "avg_bitrate", 20, 4, 0, 32),
        (f, format!("{STBL}/stsz"), "version", 0, 1, 0, 8),
        (f, format!("{STBL}/stsz"), "flags", 0, 4, 0, 24),
        (f, format!("{STBL}/stsz"), "sample_size", 4, 4, 0, 32),
        (f, format!("{STBL}/stsz"), "sample_count", 8, 4, 0, 32),
        (f, "moof/mfhd".into(), "version", 0, 1, 0, 8),
        (f, "moof/mfhd".into(), "flags", 0, 4, 0, 24),
        (f, "moof/mfhd".into(), "sequence", 4, 4, 0, 32),
        (f, "moof/traf/tfhd".into(), "version", 0, 1, 0, 8),
        (f, "moof/traf/tfhd".into(), "flags", 0, 4, 0, 24),
        (f, "moof/traf/tfhd".into(), "track_id", 4, 4, 0, 32),
        (
            f,
            "moof/traf/tfhd".into(),
            "default_sample_duration",
            8,
            4,
            0,
            32,
        ),
        (
            f,
            "moof/traf/tfhd".into(),
            "default_sample_size",
            12,
            4,
            0,
            32,
        ),
        (
            f,
            "moof/traf/tfhd".into(),
            "default_sample_flags",
            16,
            4,
            0,
            32,
        ),
        (f, "moof/traf/tfdt".into(), "version", 0, 1, 0, 8),
        (f, "moof/traf/tfdt".into(), "flags", 0, 4, 0, 24),
        (f, "moof/traf/tfdt".into(), "decode_time", 4, 8, 0, 64),
        (v, "tfdt".into(), "decode_time", 4, 4, 0, 32),
        (f, "moov/mvex/trex".into(), "version", 0, 1, 0, 8),
        (f, "moov/mvex/trex".into(), "flags", 0, 4, 0, 24),
        (
            f,
            "moov/mvex/trex".into(),
            "default_sample_flags",
            20,
            4,
            0,
            32,
        ),
        (f, "moof/traf/trun".into(), "version", 0, 1, 0, 8),
        (f, "moof/traf/trun".into(), "flags", 0, 4, 0, 24),
        (f, "moof/traf/trun".into(), "data_offset", 8, 4, 0, 32),
        (
            f,
            "moof/traf/trun".into(),
            "first_sample_flags",
            12,
            4,
            0,
            32,
        ),
        (f, "emsg".into(), "version", 0, 1, 0, 8),
        (f, "emsg".into(), "flags", 0, 4, 0, 24),
        (f, "emsg".into(), "timescale", emsg0, 4, 0, 32),
        (f, "emsg".into(), "duration", emsg0 + 8, 4, 0, 32),
        (f, "emsg".into(), "id", emsg0 + 12, 4, 0, 32),
        (f, "emsg[1]".into(), "timescale", 4, 4, 0, 32),
        (f, "emsg[1]".into(), "duration", 16, 4, 0, 32),
        (f, "emsg[1]".into(), "id", 20, 4, 0, 32),
        (
            f,
            "moov/trak/mdia/minf/dinf/dref".into(),
            "version",
            0,
            1,
            0,
            8,
        ),
        (
            f,
            "moov/trak/mdia/minf/dinf/dref".into(),
            "flags",
            0,
            4,
            0,
            24,
        ),
        (
            f,
            "moov/trak/mdia/minf/dinf/dref/url ".into(),
            "version",
            0,
            1,
            0,
            8,
        ),
        (
            f,
            "moov/trak/mdia/minf/dinf/dref/url ".into(),
            "flags",
            0,
            4,
            0,
            24,
        ),
    ];
    // Chaque champ de `FIELDS` des types listés a au moins un cas.
    let covered: BTreeSet<(FourCc, &str)> = cases
        .iter()
        .map(|c| {
            let last = sel(&c.1).0.last().unwrap().0;
            (last, c.2)
        })
        .collect();
    for kind in [
        b"mvhd", b"tkhd", b"mdhd", b"mehd", b"avc1", b"hvc1", b"avcC", b"hvcC", b"pasp", b"colr",
        b"btrt", b"esds", b"stsz", b"mfhd", b"tfhd", b"tfdt", b"trex", b"trun", b"emsg", b"dref",
        b"url ",
    ] {
        assert_ne!(field_names(*kind).len(), 0);
        for f in field_names(*kind) {
            assert!(
                covered.contains(&(*kind, f)),
                "{}.{f} sans cas",
                fourcc_text(*kind)
            );
        }
    }
    for (file, at, field, off, bytes, shift, bits) in cases {
        let path = path_of(&at.replace("[1]", "").replace("[0]", ""));
        let rank = |s: &str| -> usize {
            // Rang du dernier segment (« emsg[1] », « mehd[1] ») ou de `trak[1]`.
            s.rsplit('/')
                .next()
                .and_then(|x| x.split_once('['))
                .map_or(0, |(_, r)| r.trim_end_matches(']').parse().unwrap())
        };
        let body = if at.contains("trak[1]") {
            let p: Vec<FourCc> = path.clone();
            let traks = bmff::find_boxes(file, &[*b"moov", *b"trak"]);
            let (t, size) = traks[1];
            let (o, _) = bmff::find_boxes(&file[t..t + size], &p[1..])[0];
            t + o + 8
        } else {
            let all = bmff::find_boxes(file, &path);
            let (o, _) = all[rank(&at)];
            o + 8
        };
        // Valeur distincte, au plus `bits` bits, sans le bit de signe.
        let value = (0x0123_4567_89AB_CDEF_u64 >> (64 - bits.min(63))) as i64 | 1;
        let out =
            apply(file, &[set(&at, field, value)]).unwrap_or_else(|e| panic!("{at}.{field} : {e}"));
        assert_eq!(out.len(), file.len(), "{at}.{field}");
        assert_eq!(
            read_bits(&out, body + off, bytes, shift, bits),
            value as u64,
            "{at}.{field}"
        );
        // Seuls les octets du champ changent.
        let changed: Vec<usize> = (0..out.len()).filter(|i| out[*i] != file[*i]).collect();
        assert!(
            changed
                .iter()
                .all(|i| (body + off..body + off + bytes).contains(i)),
            "{at}.{field} : octets {changed:?}"
        );
        // Hors plage : refusé.
        if bits < 63 {
            assert!(matches!(
                apply(file, &[set(&at, field, 1i64 << bits)]),
                Err(BoxEditError::ValueOutOfRange { .. })
            ));
        }
    }
    // Champ absent d'après les drapeaux : `Unsupported`.
    let tf_off = apply(&frag, &[set("moof/traf/tfhd", "flags", 0x02_0000)]).unwrap();
    assert!(matches!(
        apply(&tf_off, &[set("moof/traf/tfhd", "default_sample_size", 1)]),
        Err(BoxEditError::Unsupported(_))
    ));
    assert!(matches!(
        apply(&frag, &[set("moof/traf/trun", "flags", 0)])
            .and_then(|b| apply(&b, &[set("moof/traf/trun", "data_offset", 1)])),
        Err(BoxEditError::Unsupported(_))
    ));
    // Les durées signées passent en complément à deux.
    let neg = apply(&frag, &[set("moof/traf/trun", "data_offset", -8)]).unwrap();
    let body = body_of(&neg, &[b"moof", b"traf", b"trun"]);
    assert_eq!(bmff::be32(&neg, body + 8) as i32, -8);
}

#[test]
fn unknown_field_is_typed_error() {
    let b = fragmented();
    assert_eq!(
        apply(&b, &[set("moov/mvhd", "rate", 1)]),
        Err(BoxEditError::UnknownField {
            kind: *b"mvhd",
            field: "rate".to_owned()
        })
    );
    assert_eq!(
        apply(
            &b,
            &[BoxEdit::Entry {
                at: sel("moof/traf/trun"),
                entry: 0,
                column: "bogus".to_owned(),
                value: 0
            }]
        ),
        Err(BoxEditError::UnknownField {
            kind: *b"trun",
            field: "bogus".to_owned()
        })
    );
    assert_eq!(
        apply(&b, &[set("moov/trak[5]", "version", 0)]),
        Err(BoxEditError::NoSuchBox("moov/trak[5]".to_owned()))
    );
    // `trun` à défauts du `tfhd` : pas de colonne `size`.
    assert!(matches!(
        apply(
            &b,
            &[BoxEdit::Entry {
                at: sel("moof/traf/trun"),
                entry: 0,
                column: "size".to_owned(),
                value: 0
            }]
        ),
        Err(BoxEditError::Unsupported(_))
    ));
    assert!(matches!(
        apply(
            &moov_first_hevc(),
            &[BoxEdit::Entry {
                at: sel(&format!("{STBL}/stss")),
                entry: 6,
                column: "sample".to_owned(),
                value: 1
            }]
        ),
        Err(BoxEditError::EntryOutOfRange { entry: 6, .. })
    ));
}

/// Octets de chaque échantillon d'après `stsz`, `stsc` et `stco` (une piste).
fn sample_bytes(b: &[u8]) -> Vec<Vec<u8>> {
    let stbl: Vec<&[u8; 4]> = vec![b"moov", b"trak", b"mdia", b"minf", b"stbl"];
    let with = |k: &'static [u8; 4]| {
        let mut p = stbl.clone();
        p.push(k);
        body_of(b, &p)
    };
    let stsz = with(b"stsz");
    let n = bmff::be32(b, stsz + 8) as usize;
    let sizes: Vec<usize> = (0..n)
        .map(|i| bmff::be32(b, stsz + 12 + 4 * i) as usize)
        .collect();
    let stco = with(b"stco");
    let chunks: Vec<usize> = (0..bmff::be32(b, stco + 4) as usize)
        .map(|i| bmff::be32(b, stco + 8 + 4 * i) as usize)
        .collect();
    let stsc = with(b"stsc");
    let runs: Vec<(usize, usize)> = (0..bmff::be32(b, stsc + 4) as usize)
        .map(|i| {
            let e = stsc + 8 + 12 * i;
            (bmff::be32(b, e) as usize, bmff::be32(b, e + 4) as usize)
        })
        .collect();
    let mut out = Vec::new();
    let mut next = 0;
    for (k, c) in chunks.iter().enumerate() {
        let per = runs.iter().rev().find(|r| r.0 <= k + 1).unwrap().1;
        let mut at = *c;
        for s in &sizes[next..(next + per).min(n)] {
            out.push(b[at..at + s].to_vec());
            at += s;
        }
        next += per;
    }
    assert_eq!(out.len(), n);
    out
}

#[test]
fn table_rewrite_resizes() {
    let b = moov_first_hevc();
    let stss = format!("{STBL}/stss");
    let before = bmff::find_boxes(&b, &path_of(&stss))[0];
    let moov = bmff::find_boxes(&b, &[*b"moov"])[0];
    let stbl = bmff::find_boxes(&b, &path_of(STBL))[0];
    // 6 synchrones (1, 3, …, 11) : une de moins.
    let out = apply(
        &b,
        &[BoxEdit::Table {
            at: sel(&stss),
            rows: vec![vec![1], vec![3], vec![5], vec![7], vec![9]],
        }],
    )
    .unwrap();
    assert_eq!(out.len(), b.len() - 4);
    let after = bmff::find_boxes(&out, &path_of(&stss))[0];
    assert_eq!((after.0, after.1), (before.0, before.1 - 4));
    assert_eq!(bmff::be32(&out, after.0 + 12), 5);
    assert_eq!(bmff::find_boxes(&out, &[*b"moov"])[0].1, moov.1 - 4);
    assert_eq!(bmff::find_boxes(&out, &path_of(STBL))[0].1, stbl.1 - 4);
    for k in ["trak", "mdia", "minf"] {
        let p = path_of(&STBL[..STBL.find(k).unwrap() + 4]);
        assert_eq!(
            bmff::find_boxes(&out, &p)[0].1 + 4,
            bmff::find_boxes(&b, &p)[0].1,
            "{k}"
        );
    }
    // `moov` en tête : `stco` suit, les échantillons sont les mêmes octets.
    assert_eq!(sample_bytes(&out), sample_bytes(&b));
    // Une cellule réécrite en place.
    let one = apply(
        &out,
        &[BoxEdit::Entry {
            at: sel(&stss),
            entry: 4,
            column: "sample".to_owned(),
            value: 10,
        }],
    )
    .unwrap();
    assert_eq!(bmff::be32(&one, after.0 + 16 + 16), 10);
    assert_eq!(one.len(), out.len());
}

#[test]
fn remove_duplicate_insert_keep_offsets() {
    let b = moov_first_hevc();
    let want = sample_bytes(&b);
    let free = BoxBuf::new(*b"free").finish();
    for edits in [
        vec![BoxEdit::Remove {
            at: sel(&format!("{STBL}/stss")),
        }],
        vec![BoxEdit::Duplicate {
            at: sel("moov/trak/tkhd"),
        }],
        vec![BoxEdit::Insert {
            parent: Some(sel("moov")),
            after: Some(sel("moov/mvhd")),
            bytes: free.clone(),
        }],
        vec![BoxEdit::Insert {
            parent: None,
            after: Some(sel("ftyp")),
            bytes: free.clone(),
        }],
    ] {
        let out = apply(&b, &edits).unwrap();
        assert_eq!(sample_bytes(&out), want, "{edits:?}");
    }
    // `after` hors de `parent` : refusé.
    assert!(matches!(
        apply(
            &b,
            &[BoxEdit::Insert {
                parent: Some(sel("moov")),
                after: Some(sel("ftyp")),
                bytes: free,
            }]
        ),
        Err(BoxEditError::BadSelector(_))
    ));
}

#[test]
fn set_size_and_truncate_do_not_fix_up() {
    let b = moov_first_hevc();
    let moov = bmff::find_boxes(&b, &[*b"moov"])[0];
    let out = apply(
        &b,
        &[BoxEdit::SetSize {
            at: sel("moov/mvhd"),
            size: 0xFFFF,
        }],
    )
    .unwrap();
    assert_eq!(out.len(), b.len());
    let mvhd = bmff::find_boxes(&b, &[*b"moov", *b"mvhd"])[0].0;
    assert_eq!(bmff::be32(&out, mvhd), 0xFFFF);
    // Rien d'autre ne change : ni le `moov`, ni `stco`.
    let changed: Vec<usize> = (0..b.len()).filter(|i| out[*i] != b[*i]).collect();
    assert!(changed.iter().all(|i| (mvhd..mvhd + 4).contains(i)));
    assert_eq!(bmff::be32(&out, moov.0), u32::try_from(moov.1).unwrap());
    let cut = apply(&b, &[BoxEdit::Truncate { len: 100 }]).unwrap();
    assert_eq!(cut, b[..100]);
    assert!(
        apply(
            &b,
            &[BoxEdit::Truncate {
                len: b.len() as u64 + 1
            }]
        )
        .is_err()
    );
    // `Bytes` : en place, borné au corps.
    let raw = apply(
        &b,
        &[BoxEdit::Bytes {
            at: sel("ftyp"),
            offset: 0,
            bytes: b"mp42".to_vec(),
        }],
    )
    .unwrap();
    assert_eq!(&raw[8..12], b"mp42");
    assert!(matches!(
        apply(
            &b,
            &[BoxEdit::Bytes {
                at: sel("ftyp"),
                offset: 8,
                bytes: vec![0; 8],
            }]
        ),
        Err(BoxEditError::ValueOutOfRange { .. })
    ));
    // `Append` : octets ajoutés tels quels.
    let more = apply(&b, &[BoxEdit::Append { bytes: vec![9; 3] }]).unwrap();
    assert_eq!(&more[b.len()..], [9, 9, 9]);
}

#[test]
fn apply_is_deterministic() {
    let b = fragmented();
    let edits = [
        BoxEdit::Insert {
            parent: Some(sel("moof[1]/traf")),
            after: None,
            bytes: BoxBuf::new(*b"free").finish(),
        },
        set("moov/mvhd", "timescale", 90_000),
        BoxEdit::Duplicate { at: sel("emsg") },
        BoxEdit::Table {
            at: sel("sidx"),
            rows: vec![vec![100, 2000, 1]],
        },
    ];
    let one = apply(&b, &edits).unwrap();
    let two = apply(&b, &edits).unwrap();
    assert_eq!(one, two);
    assert_ne!(one, b);
}

/// `sidx` et `moof` d'un fMP4 construit : chaque référence couvre son fragment après un
/// changement de taille dans un `moof`.
#[test]
fn built_fmp4_insert_in_moof_fixes_trun_and_sidx() {
    let b = fragmented();
    let out = apply(
        &b,
        &[BoxEdit::Insert {
            parent: Some(sel("moof[1]/traf")),
            after: None,
            bytes: BoxBuf::new(*b"free").finish(),
        }],
    )
    .unwrap();
    assert_eq!(out.len(), b.len() + 8);
    assert_sidx_covers_fragments(&out);
    assert_eq!(fragment_samples(&out), fragment_samples(&b));
}

/// Octets des échantillons de chaque `trun` (base = début du `moof`, tailles du `tfhd`).
fn fragment_samples(b: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for (m, _, size) in bmff::top_level(b).into_iter().filter(|t| t.1 == *b"moof") {
        let moof = &b[m..m + size];
        for (t, tsize) in bmff::find_boxes(moof, &[*b"moof", *b"traf"]) {
            let traf = &moof[t..t + tsize];
            let h = bmff::find_boxes(traf, &[*b"traf", *b"tfhd"])[0].0 + 8;
            let dsize = bmff::be32(traf, h + 12) as usize;
            let r = bmff::find_boxes(traf, &[*b"traf", *b"trun"])[0].0 + 8;
            let count = bmff::be32(traf, r + 4) as usize;
            let off = bmff::be32(traf, r + 8) as i32;
            let at = (m as i64 + i64::from(off)) as usize;
            out.push(b[at..at + count * dsize].to_vec());
        }
    }
    out
}

/// Références de chaque `sidx` de premier niveau : `(début, fin)` absolus.
fn sidx_ranges(b: &[u8]) -> Vec<Vec<(usize, usize)>> {
    let mut all = Vec::new();
    for (s, _, size) in bmff::top_level(b).into_iter().filter(|t| t.1 == *b"sidx") {
        let body = s + 8;
        let v1 = b[body] == 1;
        let (first, head) = if v1 {
            (bmff::be64(b, body + 20) as usize, 32)
        } else {
            (bmff::be32(b, body + 16) as usize, 24)
        };
        let count = usize::from(u16::from_be_bytes([b[body + head - 2], b[body + head - 1]]));
        let mut r0 = s + size + first;
        let mut refs = Vec::new();
        for k in 0..count {
            let n = (bmff::be32(b, body + head + 12 * k) & 0x7FFF_FFFF) as usize;
            refs.push((r0, r0 + n));
            r0 += n;
        }
        all.push(refs);
    }
    all
}

/// Chaque référence de chaque `sidx` va d'un fragment (boîtes de premier niveau devant le `moof`
/// comprises, comme les `emsg`) au suivant, la dernière à la fin du fichier.
fn assert_sidx_covers_fragments(b: &[u8]) {
    let top = bmff::top_level(b);
    let moofs: Vec<usize> = top
        .iter()
        .filter(|t| t.1 == *b"moof")
        .map(|t| t.0)
        .collect();
    let all = sidx_ranges(b);
    assert_ne!(all.len(), 0, "sidx attendu");
    for refs in all {
        for (r0, r1) in &refs {
            // Le `moof` couvert est dans la référence, ses données aussi.
            let inside: Vec<&usize> = moofs.iter().filter(|m| (*r0..*r1).contains(*m)).collect();
            assert_eq!(inside.len(), 1, "référence {r0}..{r1}");
            let (m, _, size) = top.iter().find(|t| t.0 == *inside[0]).copied().unwrap();
            let mdat = top.iter().find(|t| t.0 == m + size).unwrap();
            assert_eq!(mdat.1, *b"mdat");
            assert_eq!(mdat.0 + mdat.2, *r1, "fin de la référence {r0}..{r1}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Sur les sources propres de M8c (corpus généré)
// ---------------------------------------------------------------------------------------------

fn write_tmp(dir: &Path, name: &str, b: &[u8]) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, b).unwrap();
    p
}

#[test]
fn insert_in_moov_first_shifts_stco() {
    let src = crate::corpus_file("mp4_decl");
    let b = std::fs::read(&src).unwrap();
    let top: Vec<FourCc> = bmff::top_level(&b).iter().map(|t| t.1).collect();
    assert_eq!(
        top[1], *b"moov",
        "mp4_decl : moov en tête attendu ({top:?})"
    );
    let mut free = BoxBuf::new(*b"free");
    free.zeros(992);
    let out = apply(
        &b,
        &[BoxEdit::Insert {
            parent: Some(sel("moov/udta")),
            after: None,
            bytes: free.finish(),
        }],
    )
    .or_else(|_| {
        apply(
            &b,
            &[BoxEdit::Insert {
                parent: Some(sel("moov")),
                after: None,
                bytes: {
                    let mut f = BoxBuf::new(*b"free");
                    f.zeros(992);
                    f.finish()
                },
            }],
        )
    })
    .unwrap();
    assert_eq!(out.len(), b.len() + 1000);
    let dir = tempfile::tempdir().unwrap();
    let p = write_tmp(dir.path(), "out.mp4", &out);
    let old = crate::ffprobe_packets(&src);
    let new = crate::ffprobe_packets(&p);
    assert_eq!(old.len(), new.len());
    assert_ne!(old.len(), 0);
    for (o, n) in old.iter().zip(&new) {
        assert_eq!((o.pts, o.dts, o.size), (n.pts, n.dts, n.size));
        let (po, pn) = (o.pos.unwrap() as usize, n.pos.unwrap() as usize);
        assert_eq!(pn, po + 1000);
        let s = o.size as usize;
        assert_eq!(b[po..po + s], out[pn..pn + s]);
    }
}

#[test]
fn insert_in_moof_fixes_trun_and_sidx() {
    let src = crate::corpus_file("fmp4_decl");
    let b = std::fs::read(&src).unwrap();
    assert_sidx_covers_fragments(&b);
    let out = apply(
        &b,
        &[BoxEdit::Insert {
            parent: Some(sel("moof[2]/traf")),
            after: None,
            bytes: BoxBuf::new(*b"free").finish(),
        }],
    )
    .unwrap();
    assert_eq!(out.len(), b.len() + 8);
    assert_sidx_covers_fragments(&out);
    let dir = tempfile::tempdir().unwrap();
    let p = write_tmp(dir.path(), "out.mp4", &out);
    let key = |v: Vec<crate::ProbePacket>| -> Vec<(Option<i64>, u32)> {
        v.into_iter().map(|x| (x.pts, x.size)).collect()
    };
    let old = key(crate::ffprobe_packets(&src));
    assert_ne!(old.len(), 0);
    assert_eq!(old, key(crate::ffprobe_packets(&p)));
}
