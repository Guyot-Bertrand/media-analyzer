//! Lecture des MPD : modèle, positions, durées, tolérance, refus et bornes (DASH.PARSE.01 à 04,
//! DASH.CHECK.01).

#![allow(clippy::format_push_string)]

use std::path::Path;

use ma_trace::covers;

use ma_dash::{
    ContentKind, DashError, Finding, MAX_MPD_BYTES, MAX_XML_DEPTH, MAX_XML_ELEMENTS, Mpd, MpdType,
    Nanos, Url, check, is_mpd, messages, parse, sub,
};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

fn base() -> Url {
    Url::parse("http://h/p/manifest.mpd").unwrap()
}

fn ok(bytes: &[u8]) -> (Mpd, Vec<Finding>) {
    parse(bytes, &base()).unwrap()
}

fn ids(f: &[Finding]) -> Vec<&'static str> {
    f.iter().map(|f| f.def.id).collect()
}

#[covers("DASH.PARSE.01")]
#[test]
fn template_number_hierarchy() {
    let (mpd, _) = ok(&fixture("template_number.mpd"));
    assert_eq!(mpd.kind, MpdType::Static);
    assert_eq!(mpd.periods.len(), 1);
    let p = &mpd.periods[0];
    assert_eq!(p.adaptation_sets.len(), 2);
    let reps: Vec<_> = p
        .adaptation_sets
        .iter()
        .flat_map(|a| &a.representations)
        .collect();
    assert_eq!(reps.len(), 3);
    assert_eq!(p.adaptation_sets[0].kind, ContentKind::Video);
    assert_eq!(p.adaptation_sets[1].kind, ContentKind::Audio);
    let r0 = reps[0];
    assert_eq!(r0.id.as_deref(), Some("0"));
    assert_eq!(r0.bandwidth, Some(1_000_000));
    assert_eq!((r0.width, r0.height), (Some(640), Some(360)));
    assert_eq!(r0.codecs.as_deref(), Some("avc1.64001e"));
    assert_eq!(r0.frame_rate, Some((25, 1)));
    assert_eq!(r0.sar, Some((1, 1)));
    let r1 = reps[1];
    assert_eq!(r1.id.as_deref(), Some("1"));
    assert_eq!(r1.bandwidth, Some(400_000));
    assert_eq!((r1.width, r1.height), (Some(320), Some(180)));
    assert_eq!(r1.codecs.as_deref(), Some("avc1.64000c"));
    assert_eq!(r1.frame_rate, Some((25, 1)));
    let r2 = reps[2];
    assert_eq!(r2.id.as_deref(), Some("2"));
    assert_eq!(r2.bandwidth, Some(64_000));
    assert_eq!(r2.codecs.as_deref(), Some("mp4a.40.2"));
    assert_eq!(r2.audio_sampling_rate, Some(48_000));
    assert_eq!(
        r2.audio_channels.as_ref().unwrap().value.as_deref(),
        Some("2")
    );
    let t = r0.segment_info.template.as_ref().unwrap();
    assert_eq!(t.common.timescale, Some(1_000_000));
    assert_eq!(t.common.duration, Some(2_000_000));
    assert_eq!(t.common.start_number, Some(1));
    assert_eq!(
        t.media.as_deref(),
        Some("seg-$RepresentationID$-$Number$.m4s")
    );
    assert_eq!(mpd.media_presentation_duration, Some(Nanos(12_000_000_000)));
    assert_eq!(mpd.min_buffer_time, Some(Nanos(4_000_000_000)));
    assert_eq!(
        mpd.profiles,
        vec!["urn:mpeg:dash:profile:isoff-live:2011".to_owned()]
    );
}

/// `@startWithSAP` : attribut commun, celui de la Representation l'emporte.
#[covers("DASH.PARSE.01", "DASH.CHECK.07")]
#[test]
fn start_with_sap_inherited_and_overridden() {
    let read = |set: &str| {
        let xml = format!(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT4S" minBufferTime="PT2S" profiles="urn:mpeg:dash:profile:isoff-live:2011"><Period><AdaptationSet {set} mimeType="video/mp4"><Representation id="0" bandwidth="1"/><Representation id="1" bandwidth="2" startWithSAP="3"/></AdaptationSet></Period></MPD>"#
        );
        let (mpd, _) = ok(xml.as_bytes());
        let a = &mpd.periods[0].adaptation_sets[0];
        let reps: Vec<_> = a.representations.iter().map(|r| r.start_with_sap).collect();
        (a.start_with_sap, reps)
    };
    assert_eq!(
        read(r#"startWithSAP="1""#),
        (Some(1), vec![Some(1), Some(3)])
    );
    assert_eq!(read(""), (None, vec![None, Some(3)]));
}

#[covers("DASH.PARSE.01")]
#[test]
fn codecs_inherited_and_overridden() {
    let (mpd, _) = ok(&fixture("paths.mpd"));
    let a = &mpd.periods[0].adaptation_sets[0];
    assert_eq!(a.representations[0].codecs.as_deref(), Some("avc1.64001f"));
    assert_eq!(a.representations[1].codecs.as_deref(), Some("avc1.4d401e"));
    assert_eq!(a.representations[0].mime_type.as_deref(), Some("video/mp4"));
    assert_eq!(a.representations[1].frame_rate, Some((30000, 1001)));
}

#[covers("DASH.PARSE.01")]
#[test]
fn paths_and_lines() {
    let (mpd, _) = ok(&fixture("paths.mpd"));
    assert_eq!(mpd.pos.path.0, "MPD");
    assert_eq!(mpd.pos.line, 2);
    assert_eq!(mpd.pos.end_line, 14);
    let a = &mpd.periods[0].adaptation_sets[0];
    let r = &a.representations[0];
    assert_eq!(
        r.pos.path.0,
        "Period[0]/AdaptationSet[0]/Representation[v720]"
    );
    assert_eq!((r.pos.line, r.pos.end_line), (5, 7));
    let empty = &a.representations[1];
    assert_eq!(
        empty.pos.path.0,
        "Period[0]/AdaptationSet[0]/Representation[v360]"
    );
    assert_eq!((empty.pos.line, empty.pos.end_line), (8, 8));
    let t = r.segment_info.template.as_ref().unwrap();
    assert_eq!(
        t.pos.path.0,
        "Period[0]/AdaptationSet[0]/Representation[v720]/SegmentTemplate[0]"
    );
    let audio = &mpd.periods[0].adaptation_sets[1];
    assert_eq!(audio.pos.path.0, "Period[0]/AdaptationSet[1]");
    assert_eq!(audio.lang.as_deref(), Some("fr"));
    assert_eq!(audio.kind, ContentKind::Audio);
    // Sans @id : rang.
    assert_eq!(
        audio.representations[0].pos.path.0,
        "Period[0]/AdaptationSet[1]/Representation[0]"
    );
    assert_eq!(audio.representations[0].id, None);
}

fn with_duration(d: &str) -> Vec<u8> {
    format!(
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\"\n mediaPresentationDuration=\"{d}\">\n<Period/>\n</MPD>"
    )
    .into_bytes()
}

#[covers("DASH.PARSE.02")]
#[test]
fn durations_exact() {
    for (d, ns) in [
        ("PT1H2M3.5S", 3_723_500_000_000_u64),
        ("P1DT2H", 93_600_000_000_000),
        ("PT0S", 0),
        ("PT0.000000001S", 1),
    ] {
        let (mpd, f) = ok(&with_duration(d));
        assert_eq!(mpd.media_presentation_duration, Some(Nanos(ns)), "{d}");
        assert!(f.is_empty(), "{d}: {f:?}");
    }
    assert!((Nanos(3_723_500_000_000).secs_f64() - 3723.5).abs() < 1e-9);
    let (mpd, f) = ok(&with_duration("PTxS"));
    assert_eq!(mpd.media_presentation_duration, None);
    assert_eq!(ids(&f), ["dash-malformed-attribute"]);
    assert_eq!(f[0].pos.line, 1);
    assert_eq!(f[0].pos.path.0, "MPD@mediaPresentationDuration");
    let (_, f) = ok(&with_duration("P1Y"));
    assert_eq!(ids(&f), ["dash-malformed-attribute"]);
    assert!(
        f[0].params
            .iter()
            .any(|(n, v)| *n == "reason" && *v == ma_core::Param::Text("calendar".into()))
    );
}

#[covers("DASH.PARSE.02")]
#[test]
fn period_starts_resolved() {
    let (mpd, f) = ok(&fixture("periods.mpd"));
    assert!(f.is_empty(), "{f:?}");
    let s: Vec<_> = mpd
        .periods
        .iter()
        .map(|p| (p.resolved_start, p.resolved_duration))
        .collect();
    assert_eq!(
        s,
        [
            (Nanos(0), Some(Nanos(10_000_000_000))),
            (Nanos(10_000_000_000), Some(Nanos(12_500_000_000))),
            (Nanos(22_500_000_000), Some(Nanos(7_500_000_000))),
        ]
    );
    assert_eq!(mpd.periods[1].start, None);
}

const CLEAN: &str = r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT4S">
<Period id="p"><AdaptationSet contentType="video" codecs="avc1.4d401f">
<Representation id="r" bandwidth="100"/></AdaptationSet></Period></MPD>"#;

const SLOPPY: &str = "\u{feff}<?xml version=\"1.0\"?>\n<!-- un commentaire -->\n<dash:MPD xmlns:dash=\"urn:mpeg:dash:schema:mpd:2011\" xmlns:x=\"urn:example:x\" type=\"static\" mediaPresentationDuration=\"PT4S\">\n<dash:Period id=\"p\"><![CDATA[ du texte ]]><x:Foo/><x:Foo/><dash:AdaptationSet contentType=\"video\" codecs=\"avc1.4d401f\">\n<dash:Representation id=\"r\" bandwidth=\"100\"/></dash:AdaptationSet></dash:Period></dash:MPD>";

/// Résumé du modèle sans les positions.
fn shape(m: &Mpd) -> String {
    let mut s = format!("{:?} {:?}", m.kind, m.media_presentation_duration);
    for p in &m.periods {
        s += &format!(" P{:?}", p.id);
        for a in &p.adaptation_sets {
            s += &format!(" A{:?}{:?}{:?}", a.kind, a.codecs, a.lang);
            for r in &a.representations {
                s += &format!(" R{:?}{:?}{:?}", r.id, r.bandwidth, r.codecs);
            }
        }
    }
    s
}

#[covers("DASH.PARSE.03")]
#[test]
fn sloppy_mpd_same_model() {
    let (clean, f) = ok(CLEAN.as_bytes());
    assert!(f.is_empty(), "{f:?}");
    let (sloppy, f) = ok(SLOPPY.as_bytes());
    assert_eq!(shape(&clean), shape(&sloppy));
    assert_eq!(ids(&f), ["dash-unknown-element"]);
    assert_eq!(f[0].severity, ma_core::Severity::Info);
    assert_eq!(f[0].sub_family, sub::MPD);
    assert_eq!(sloppy.elements.len(), 2);
    assert_eq!(sloppy.elements[1].path.0, "Period[0]/Foo[1]");
}

#[covers("DASH.PARSE.03")]
#[test]
fn doctype_refused() {
    let external = "<?xml version=\"1.0\"?>\n<!DOCTYPE MPD [\n<!ENTITY s SYSTEM \"file:///home/demo/secret\">\n]>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">&s;</MPD>";
    let e = parse(external.as_bytes(), &base()).unwrap_err();
    assert!(matches!(e, DashError::Doctype { line: 2 }), "{e:?}");
    assert!(!format!("{e:?} {e}").contains("/home/demo/secret"));
    assert_eq!(e.id(), "dash-doctype-refused");

    let mut laughs =
        String::from("<?xml version=\"1.0\"?>\n<!DOCTYPE MPD [\n<!ENTITY l0 \"lol\">\n");
    for i in 1..10 {
        let prev = format!("&l{};", i - 1).repeat(10);
        laughs += &format!("<!ENTITY l{i} \"{prev}\">\n");
    }
    laughs += "]>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" profiles=\"&l9;\">&l9;</MPD>";
    ma_testkit::reset_vm_hwm();
    let before = ma_testkit::vm_hwm();
    let e = parse(laughs.as_bytes(), &base()).unwrap_err();
    assert!(matches!(e, DashError::Doctype { .. }), "{e:?}");
    assert!(ma_testkit::vm_hwm().saturating_sub(before) < 8 << 20);

    // Sans DOCTYPE, une entité inconnue dans un attribut n'est pas étendue.
    let (mpd, f) = ok(
        b"<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" profiles=\"&s;\" type=\"static\"><Period/></MPD>",
    );
    assert_eq!(mpd.profiles, Vec::<String>::new());
    assert_eq!(ids(&f), ["dash-malformed-attribute"]);
}

#[covers("DASH.PARSE.03")]
#[test]
fn too_large_refused() {
    let mut big = CLEAN.as_bytes().to_vec();
    big.resize(usize::try_from(MAX_MPD_BYTES).unwrap() + 1, b' ');
    let e = parse(&big, &base()).unwrap_err();
    assert!(
        matches!(
            e,
            DashError::TooLarge {
                limit: "MAX_MPD_BYTES"
            }
        ),
        "{e:?}"
    );
    assert_eq!(e.id(), "dash-too-large");

    let depth = MAX_XML_DEPTH as usize + 1;
    let deep = format!(
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">{}{}</MPD>",
        "<x>".repeat(depth - 1),
        "</x>".repeat(depth - 1)
    );
    let e = parse(deep.as_bytes(), &base()).unwrap_err();
    assert!(
        matches!(
            e,
            DashError::TooLarge {
                limit: "MAX_XML_DEPTH"
            }
        ),
        "{e:?}"
    );
    // 64 niveaux passent.
    let deep = format!(
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">{}{}</MPD>",
        "<x>".repeat(depth - 2),
        "</x>".repeat(depth - 2)
    );
    assert!(parse(deep.as_bytes(), &base()).is_ok());

    let many = format!(
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">{}</MPD>",
        "<a/>".repeat(MAX_XML_ELEMENTS as usize)
    );
    let e = parse(many.as_bytes(), &base()).unwrap_err();
    assert!(
        matches!(
            e,
            DashError::TooLarge {
                limit: "MAX_XML_ELEMENTS"
            }
        ),
        "{e:?}"
    );
}

fn latin1_mpd(encoding: &str) -> Vec<u8> {
    let mut v = format!("<?xml version=\"1.0\" encoding=\"{encoding}\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\"><Period><AdaptationSet lang=\"").into_bytes();
    v.push(0xE9); // « é » en ISO-8859-1
    v.extend_from_slice(b"\"/></Period></MPD>");
    v
}

fn utf16(text: &str, le: bool) -> Vec<u8> {
    let mut v = if le {
        vec![0xFF, 0xFE]
    } else {
        vec![0xFE, 0xFF]
    };
    for u in text.encode_utf16() {
        v.extend_from_slice(&if le { u.to_le_bytes() } else { u.to_be_bytes() });
    }
    v
}

const UTF8_E: &str = "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\"><Period><AdaptationSet lang=\"é\"/></Period></MPD>";

#[covers("DASH.PARSE.03")]
#[test]
fn utf16_and_latin1_mpd() {
    // Déclaré UTF-16 sans BOM : refusé ; la référence est le même texte sans déclaration.
    assert!(matches!(
        parse(UTF8_E.as_bytes(), &base()),
        Err(DashError::Encoding)
    ));
    let (reference, _) = ok(UTF8_E.replace(" encoding=\"UTF-16\"", "").as_bytes());
    assert_eq!(
        reference.periods[0].adaptation_sets[0].lang.as_deref(),
        Some("é")
    );
    for bytes in [
        utf16(UTF8_E, true),
        utf16(UTF8_E, false),
        latin1_mpd("ISO-8859-1"),
    ] {
        let (m, f) = ok(&bytes);
        assert!(f.is_empty(), "{f:?}");
        assert_eq!(shape(&m), shape(&reference));
        assert_eq!(m.periods[0].adaptation_sets[0].pos.line, 2);
    }
    let e = parse(&latin1_mpd("Shift_JIS"), &base()).unwrap_err();
    assert!(matches!(e, DashError::Encoding), "{e:?}");
    assert_eq!(e.id(), "dash-encoding-unsupported");
}

#[covers("DASH.PARSE.04")]
#[test]
fn not_mpd() {
    let e = parse(
        b"<?xml version=\"1.0\"?><SmoothStreamingMedia MajorVersion=\"2\"/>",
        &base(),
    )
    .unwrap_err();
    assert!(
        matches!(&e, DashError::NotMpd { root } if root == "SmoothStreamingMedia"),
        "{e:?}"
    );
    assert_eq!(e.id(), "dash-not-mpd");
    let cut = &CLEAN.as_bytes()[..CLEAN.len() - 40];
    let e = parse(cut, &base()).unwrap_err();
    assert!(matches!(e, DashError::Xml { line } if line >= 3), "{e:?}");
    assert_eq!(e.id(), "dash-xml-malformed");

    assert!(is_mpd(&fixture("template_number.mpd")));
    assert!(is_mpd(SLOPPY.as_bytes()));
    assert!(is_mpd(&utf16(UTF8_E, true)));
    assert!(is_mpd(&utf16(UTF8_E, false)));
    assert!(!is_mpd(b"#EXTM3U\n#EXT-X-VERSION:3\n"));
    assert!(!is_mpd(
        b"<?xml version=\"1.0\"?>\n<!-- <MPD> -->\n<SmoothStreamingMedia/>"
    ));
    // Tête tronquée (sonde) : la racine suffit.
    assert!(is_mpd(&fixture("template_number.mpd")[..200]));
}

/// R10.
#[covers("DASH.PARSE.01")]
#[test]
fn byte_range_inverted() {
    let mpd = b"<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\"><Period><AdaptationSet><Representation id=\"r\">\n<SegmentList duration=\"1\">\n<SegmentURL media=\"a.mp4\" mediaRange=\"2000-1999\"/>\n<SegmentURL media=\"a.mp4\" mediaRange=\"0-1999\"/>\n</SegmentList></Representation></AdaptationSet></Period></MPD>";
    let (m, f) = ok(mpd);
    assert_eq!(ids(&f), ["dash-malformed-attribute"]);
    assert_eq!(f[0].pos.line, 3);
    let urls = &m.periods[0].adaptation_sets[0].representations[0]
        .segment_info
        .list
        .as_ref()
        .unwrap()
        .urls;
    assert_eq!(urls[0].media_range, None);
    assert_eq!(
        urls[1].media_range,
        Some(ma_dash::ByteRange {
            start: 0,
            end_incl: 1999
        })
    );
}

#[covers("DASH.CHECK.01")]
#[test]
fn catalog_complete() {
    let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let issues = ma_testkit::check_catalog(messages::MESSAGES, &locales);
    assert!(issues.is_empty(), "{issues:?}");
    for def in messages::MESSAGES {
        assert!(sub::ALL.contains(&messages::sub_family(def)), "{}", def.id);
    }
    assert_eq!(sub::ALL.len(), 11);
}

#[covers("DASH.CHECK.01")]
#[test]
fn finding_to_message() {
    let (_, f) = ok(&with_duration("PTxS"));
    let m = f[0].to_message();
    assert_eq!(m.family, ma_core::Family::Dash);
    assert_eq!(m.sub_family, sub::MPD);
    let p = |n: &str| {
        m.params
            .iter()
            .find(|(k, _)| *k == n)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(p("playlist"), Some(ma_core::Param::Text("master".into())));
    assert_eq!(p("line"), Some(ma_core::Param::UInt(1)));
    assert_eq!(
        p("path"),
        Some(ma_core::Param::Text("MPD@mediaPresentationDuration".into()))
    );
}

/// Revue C2 : un `@id` démesuré et de nombreux enfants ne multiplient pas la mémoire retenue par
/// les chemins (id borné, rang à défaut).
#[covers("DASH.PARSE.03")]
#[test]
fn long_id_paths_bounded() {
    let id = "i".repeat(100_000);
    let mpd = format!(
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" xmlns:a=\"urn:x\"><Period><AdaptationSet><Representation id=\"{id}\">{}</Representation><Representation id=\"a/b\"/></AdaptationSet></Period></MPD>",
        "<a:b/>".repeat(1_000)
    );
    let (m, f) = ok(mpd.as_bytes());
    let retained: usize = m.elements.iter().map(|p| p.path.0.len()).sum::<usize>()
        + f.iter().map(|f| f.pos.path.0.len()).sum::<usize>();
    assert_eq!(m.elements.len(), 1_000);
    assert!(retained < 1_000 * 200, "{retained}");
    let reps = &m.periods[0].adaptation_sets[0].representations;
    assert_eq!(
        reps[0].pos.path.0,
        "Period[0]/AdaptationSet[0]/Representation[0]"
    );
    assert_eq!(reps[0].id.as_deref(), Some(id.as_str()));
    // Un id qui rendrait le chemin ambigu : rang.
    assert_eq!(
        reps[1].pos.path.0,
        "Period[0]/AdaptationSet[0]/Representation[1]"
    );
}

/// Revue C2 : au-delà de `MAX_PATH_BYTES` octets de chemins retenus, le MPD est refusé.
#[covers("DASH.PARSE.03")]
#[test]
fn path_budget_refused() {
    let id = "i".repeat(120);
    let name = "n".repeat(64);
    let mpd = format!(
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" xmlns:a=\"urn:x\"><Period><AdaptationSet><Representation id=\"{id}\">{}</Representation></AdaptationSet></Period></MPD>",
        format!("<a:{name}/>").repeat(200_000)
    );
    assert!(mpd.len() < usize::try_from(MAX_MPD_BYTES).unwrap());
    let e = parse(mpd.as_bytes(), &base()).unwrap_err();
    assert!(
        matches!(
            e,
            DashError::TooLarge {
                limit: "MAX_PATH_BYTES"
            }
        ),
        "{e:?}"
    );
    const { assert!(ma_dash::MAX_PATH_BYTES < 200_000 * 200) };
}

/// Revue M2, M5, M7.
#[covers("DASH.PARSE.01")]
#[test]
fn review_minors() {
    // Un élément étranger homonyme ne décale pas le rang des Period.
    let (m, _) = ok(b"<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" xmlns:x=\"urn:x\"><x:Period/><Period/></MPD>");
    assert_eq!(m.periods[0].pos.path.0, "Period[0]");
    // audioSamplingRate illisible : signalé.
    let (_, f) = ok(b"<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\"><Period><AdaptationSet><Representation id=\"a\" audioSamplingRate=\"x\"/></AdaptationSet></Period></MPD>");
    assert_eq!(ids(&f), ["dash-malformed-attribute"]);
    // dash-findings-capped situé sur la racine.
    let many = format!(
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">\n<Period>{}</Period></MPD>",
        "<AdaptationSet id=\"x\"/>".repeat(1_001)
    );
    let (_, f) = ok(many.as_bytes());
    let capped = f
        .iter()
        .find(|f| f.def.id == "dash-findings-capped")
        .unwrap();
    assert_eq!((capped.pos.line, capped.pos.path.0.as_str()), (1, "MPD"));
}

/// Sous-titres rangés dans un MP4, sans `@contentType` : reconnus à `@codecs`, où qu'il soit écrit.
#[covers("DASH.PARSE.01")]
#[test]
fn subtitles_in_mp4_are_text() {
    let kind = |set: &str, rep: &str| {
        let text = format!(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011"><Period><AdaptationSet {set}><Representation id="t" {rep}/></AdaptationSet></Period></MPD>"#
        );
        ok(text.as_bytes()).0.periods[0].adaptation_sets[0].kind
    };
    let mp4 = r#"mimeType="application/mp4""#;
    for codecs in [
        r#"codecs="stpp""#,
        r#"codecs="stpp.ttml.im1t""#,
        r#"codecs="wvtt""#,
    ] {
        let both = format!("{mp4} {codecs}");
        for (set, rep) in [(both.as_str(), ""), (mp4, codecs), ("", both.as_str())] {
            assert_eq!(kind(set, rep), ContentKind::Text, "{set} | {rep}");
        }
    }
    assert_eq!(kind(mp4, r#"codecs="tx3g""#), ContentKind::Other);
    assert_eq!(kind(mp4, ""), ContentKind::Other);
}

/// `cenc:default_KID` à plusieurs UUID : une liste, tous gardés et dits.
#[covers("DASH.ENC.01")]
#[test]
fn several_default_kids() {
    const A: &str = "01234567-89ab-cdef-0123-456789abcdef";
    const B: &str = "11111111-89ab-cdef-0123-456789abcdef";
    let of = |kids: &str| {
        let text = format!(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" xmlns:cenc="urn:mpeg:cenc:2013"><Period><AdaptationSet><ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc" cenc:default_KID="{kids}"/></AdaptationSet></Period></MPD>"#
        );
        let (mpd, found) = ok(text.as_bytes());
        let said = check(&mpd, &base());
        let said = said.into_iter().find(|f| f.def.id == "dash-protected");
        let kid = said.unwrap().params.into_iter().find(|(k, _)| *k == "kid");
        let kids = &mpd.periods[0].adaptation_sets[0].content_protection[0].default_kids;
        (kids.len(), kid.unwrap().1, ids(&found))
    };
    let text = |t: String| ma_core::Param::Text(t);
    assert_eq!(of(A), (1, text(A.to_owned()), vec![]));
    assert_eq!(
        of(&format!("{A} {B}")),
        (2, text(format!("{A},{B}")), vec![])
    );
    let bad = vec!["dash-malformed-attribute"];
    assert_eq!(of(&format!("{A} x")), (1, text(A.to_owned()), bad.clone()));
    assert_eq!(of(""), (0, text("none".to_owned()), bad));
}
