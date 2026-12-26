//! Contrôles du MPD sans réseau (DASH.CHECK.02, .03, .04, .10, .11, DASH.PROFILE.01,
//! DASH.PERIOD.02, DASH.EVENT.03, DASH.LIVE.01, DASH.ENC.01).

use std::fmt::Write as _;
use std::path::Path;
use std::sync::LazyLock;

use ma_core::{Param, Severity};
use ma_trace::covers;

use ma_dash::{
    Finding, IOP_RULES, MAX_TIMELINE_WORK, RepRef, Url, base_url_findings_cancellable, check,
    check_cancellable, drm_system_of_uuid, live_window, messages, parse, parse_datetime, sub,
};

fn loc() -> Url {
    Url::parse("http://h/c/manifest.mpd").unwrap()
}

/// MPD propre (`fixtures/rules/clean.mpd`) : un `AdaptationSet` vidéo, deux Representations, modèle à `$Number$`.
static CLEAN: LazyLock<String> = LazyLock::new(|| fixture("clean.mpd"));

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/rules")
            .join(name),
    )
    .unwrap()
}

fn run(text: &str) -> (Vec<Finding>, Vec<Finding>) {
    let (mpd, parsed) = parse(text.as_bytes(), &loc()).unwrap();
    (parsed, check(&mpd, &loc()))
}

fn checked(text: &str) -> Vec<Finding> {
    run(text).1
}

fn param(f: &Finding, name: &str) -> Param {
    f.params
        .iter()
        .find(|(n, _)| *n == name)
        .map_or_else(|| panic!("{} sans {name}", f.def.id), |(_, v)| v.clone())
}

fn txt(f: &Finding, name: &str) -> String {
    match param(f, name) {
        Param::Text(t) => t,
        p => panic!("{name} : {p:?}"),
    }
}

fn summary(f: &[Finding]) -> Vec<(&'static str, String)> {
    f.iter().map(|f| (f.def.id, f.pos.path.0.clone())).collect()
}

fn corpus_mpd(name: &str) -> String {
    std::fs::read_to_string(ma_testkit::corpus_dir().join(name).join("manifest.mpd")).unwrap()
}

#[test]
fn clean_is_clean() {
    let (p, c) = run(&CLEAN);
    assert!(p.is_empty(), "{:?}", summary(&p));
    assert!(c.is_empty(), "{:?}", summary(&c));
}

/// Chaque MPD construit lève exactement son message, au chemin attendu.
#[covers("DASH.CHECK.02")]
#[covers("DASH.PERIOD.02")]
#[covers("DASH.EVENT.03")]
#[covers("DASH.CHECK.04")]
#[covers("DASH.CHECK.10")]
#[test]
#[allow(clippy::too_many_lines)]
fn each_message_exactly() {
    let p0 = "Period[0]";
    let as0 = "Period[0]/AdaptationSet[0]";
    let cases: Vec<(String, &str, String)> = vec![
        (
            CLEAN.replace(r#" profiles="urn:mpeg:dash:profile:isoff-live:2011""#, ""),
            "dash-missing-attribute",
            "MPD@profiles".into(),
        ),
        (
            CLEAN.replace(r#" minBufferTime="PT2S""#, ""),
            "dash-missing-attribute",
            "MPD@minBufferTime".into(),
        ),
        (
            CLEAN
                .replace(r#" mediaPresentationDuration="PT10S""#, "")
                .replace(r#" duration="PT10S""#, ""),
            "dash-missing-attribute",
            "MPD@mediaPresentationDuration".into(),
        ),
        (
            CLEAN.replace(r#"<Representation id="1" "#, "<Representation "),
            "dash-missing-attribute",
            format!("{as0}/Representation[1]@id"),
        ),
        (
            CLEAN.replace(r#" bandwidth="2000""#, ""),
            "dash-missing-attribute",
            format!("{as0}/Representation[1]@bandwidth"),
        ),
        (
            CLEAN.replace(r#"id="1" bandwidth"#, r#"id="0" bandwidth"#),
            "dash-duplicate-id",
            format!("{as0}/Representation[0]"),
        ),
        (
            CLEAN.replace(r#"id="1" bandwidth"#, r#"id="a b" bandwidth"#),
            "dash-malformed-attribute",
            format!("{as0}/Representation[a b]"),
        ),
        (
            CLEAN.replace("-$Number$.m4s", "-$Number$-$Time$.m4s"),
            "dash-template-invalid",
            format!("{as0}/SegmentTemplate[0]@media"),
        ),
        (
            CLEAN.replace(r#" duration="2000""#, ""),
            "dash-template-invalid",
            format!("{as0}/SegmentTemplate[0]@media"),
        ),
        (
            CLEAN.replace(
                r#"<SegmentTemplate timescale="1000" duration="2000" media="s-$RepresentationID$-$Number$.m4s" initialization="i-$RepresentationID$.m4s"/>"#,
                "",
            )
            .replace(
                r#"<Representation id="1" bandwidth="2000"/>"#,
                r#"<Representation id="1" bandwidth="2000"><BaseURL>v1.mp4</BaseURL></Representation>"#,
            )
            .replace("isoff-live:2011", "full:2011"),
            "dash-no-segment-info",
            format!("{as0}/Representation[0]"),
        ),
        (
            // Audio : le nombre de segments des deux Representations diffère (1 s et 2 s).
            CLEAN
                .replace("video", "audio")
                .replace(r#"minBufferTime="PT2S""#, r#"minBufferTime="PT2S" maxSegmentDuration="PT1S""#)
                .replace(
                    r#"<Representation id="1" bandwidth="2000"/>"#,
                    r#"<Representation id="1" bandwidth="2000"><SegmentTemplate timescale="1000" duration="1000" media="t-$Number$.m4s"/></Representation>"#,
                ),
            "dash-segment-too-long",
            format!("{as0}/Representation[0]"),
        ),
        (
            CLEAN.replace(r#"bandwidth="2000""#, r#"bandwidth="1000""#),
            "dash-bandwidth-duplicate",
            as0.into(),
        ),
        (
            CLEAN.replace(
                r#"<Representation id="1" bandwidth="2000"/>"#,
                r#"<Representation id="1" bandwidth="2000" codecs="hvc1.1.6.L93.B0"/>"#,
            ),
            "dash-adaptationset-mixed",
            format!("{as0}#codec"),
        ),
        (
            CLEAN.replace(
                "</Period>",
                r#"</Period><Period id="p1" start="PT9S" duration="PT1S"><AdaptationSet id="0" contentType="video" mimeType="video/mp4" codecs="avc1.64001e"><SegmentTemplate timescale="1000" duration="1000" media="t-$RepresentationID$-$Number$.m4s"/><Representation id="0" bandwidth="1000"/></AdaptationSet></Period>"#,
            )
            .replace(r#"duration="PT10S""#, r#"duration="PT10S" start="PT0S""#),
            "dash-period-overlap",
            "Period[1]".into(),
        ),
        (
            CLEAN.replace(
                "</Period>",
                r#"</Period><Period id="p1" start="PT11S" duration="PT1S"><AdaptationSet id="0" contentType="video" mimeType="video/mp4" codecs="avc1.64001e"><SegmentTemplate timescale="1000" duration="1000" media="t-$RepresentationID$-$Number$.m4s"/><Representation id="0" bandwidth="1000"/></AdaptationSet></Period>"#,
            )
            .replace(r#"mediaPresentationDuration="PT10S""#, r#"mediaPresentationDuration="PT12S""#),
            "dash-period-gap",
            "Period[1]".into(),
        ),
        (
            CLEAN.replace(r#"mediaPresentationDuration="PT10S""#, r#"mediaPresentationDuration="PT12S""#),
            "dash-period-sum-mismatch",
            "Period[0]".into(),
        ),
        (
            CLEAN.replace(
                "</Period>",
                r#"</Period><Period id="p1" duration="PT0S"/>"#,
            ),
            "dash-period-empty",
            "Period[1]".into(),
        ),
        (
            CLEAN.replace(
                "<AdaptationSet",
                r#"<EventStream timescale="1"><Event id="1" presentationTime="1"/></EventStream><AdaptationSet"#,
            ),
            "dash-missing-attribute",
            format!("{p0}/EventStream[0]@schemeIdUri"),
        ),
        (
            CLEAN.replace(
                "<AdaptationSet",
                r#"<EventStream schemeIdUri="urn:x" timescale="1"><Event id="1" presentationTime="1">a</Event><Event id="1" presentationTime="1">b</Event></EventStream><AdaptationSet"#,
            ),
            "dash-event-id-conflict",
            format!("{p0}/EventStream[0]/Event[1]"),
        ),
        (
            CLEAN.replace(
                "<AdaptationSet",
                r#"<EventStream schemeIdUri="urn:x" timescale="1"><Event id="7" presentationTime="11"/></EventStream><AdaptationSet"#,
            ),
            "dash-event-after-period",
            format!("{p0}/EventStream[0]/Event[7]"),
        ),
        (
            CLEAN
                .replace("video", "audio")
                .replace(
                    r#"<Representation id="0" bandwidth="1000"/>"#,
                    r#"<Representation id="0" bandwidth="1000"><SegmentTemplate timescale="1000" duration="2000" media="o-$Number$.m4s"><SegmentTimeline><S t="0" d="2000"/><S d="4000"/><S d="2000" r="1"/></SegmentTimeline></SegmentTemplate></Representation>"#,
                ),
            "dash-segment-duration-deviation",
            format!("{as0}/Representation[0]"),
        ),
        (
            CLEAN
                .replace("video", "audio")
                .replace(
                    r#"<Representation id="0" bandwidth="1000"/>"#,
                    r#"<Representation id="0" bandwidth="1000"><SegmentTemplate timescale="1000" media="o-$Number$.m4s"><SegmentTimeline><S t="0" d="2000" r="2"/></SegmentTimeline></SegmentTemplate></Representation>"#,
                ),
            "dash-representation-duration-mismatch",
            format!("{as0}/Representation[0]"),
        ),
        (
            CLEAN
                .replace(
                    r#"<Representation id="0" bandwidth="1000"/>"#,
                    r#"<Representation id="0" bandwidth="1000"><SegmentTemplate timescale="1000" media="o-$Number$.m4s"><SegmentTimeline><S t="0" d="2000" r="4"/></SegmentTimeline></SegmentTemplate></Representation>"#,
                )
                .replace(
                    r#"<Representation id="1" bandwidth="2000"/>"#,
                    r#"<Representation id="1" bandwidth="2000"><SegmentTemplate timescale="1000" media="o-$Number$.m4s"><SegmentTimeline><S t="0" d="2500" r="3"/></SegmentTimeline></SegmentTemplate></Representation>"#,
                ),
            "dash-segment-count-mismatch",
            format!("{as0}/Representation[1]"),
        ),
        (
            CLEAN
                .replace(
                    r#"codecs="avc1.64001e">"#,
                    r#"codecs="avc1.64001e" bitstreamSwitching="true">"#,
                )
                .replace(
                    r#"<Representation id="1" bandwidth="2000"/>"#,
                    r#"<Representation id="1" bandwidth="2000" codecs="avc1.4d401e"/>"#,
                ),
            "dash-bitstream-switching-incompatible",
            as0.into(),
        ),
        (
            CLEAN.replace(
                "<AdaptationSet",
                r#"<EventStream schemeIdUri="urn:x" timescale="0"><Event id="1" presentationTime="1"/></EventStream><AdaptationSet"#,
            ),
            "dash-malformed-attribute",
            format!("{p0}/EventStream[0]@timescale"),
        ),
        (
            CLEAN.replace(
                "</Period>",
                r#"</Period><Period id="p0" duration="PT0S"><AdaptationSet id="0" contentType="video" mimeType="video/mp4" codecs="avc1.64001e"><SegmentTemplate timescale="1000" duration="1000" media="t-$RepresentationID$-$Number$.m4s"/><Representation id="0" bandwidth="1000"/></AdaptationSet></Period>"#,
            ),
            "dash-duplicate-id",
            "Period[1]".into(),
        ),
        (
            CLEAN.replace(
                "</AdaptationSet>",
                r#"</AdaptationSet><AdaptationSet id="0" contentType="audio" mimeType="audio/mp4" codecs="mp4a.40.2"><SegmentTemplate timescale="1000" duration="2000" media="a-$Number$.m4s"/><Representation id="a" bandwidth="64000"/></AdaptationSet>"#,
            ),
            "dash-duplicate-id",
            "Period[0]/AdaptationSet[1]".into(),
        ),
        (
            CLEAN.replace(r#" timescale="1000" duration="2000""#, r#" timescale="0" duration="2000""#),
            "dash-malformed-attribute",
            format!("{as0}/SegmentTemplate[0]@timescale"),
        ),
        (
            // Une BaseURL du MPD ne désigne pas le fichier d'une Representation.
            CLEAN
                .replace(
                    r#"<SegmentTemplate timescale="1000" duration="2000" media="s-$RepresentationID$-$Number$.m4s" initialization="i-$RepresentationID$.m4s"/>"#,
                    "",
                )
                .replace(
                    r#"<Representation id="1" bandwidth="2000"/>"#,
                    r#"<Representation id="1" bandwidth="2000"><BaseURL>v1.mp4</BaseURL></Representation>"#,
                )
                .replace("isoff-live:2011", "full:2011")
                .replace("<Period", "<BaseURL>http://cdn/x/</BaseURL><Period"),
            "dash-no-segment-info",
            format!("{as0}/Representation[0]"),
        ),
        (
            // Period précédente sans @duration : le recul de @start est vu.
            CLEAN
                .replace(r#"<Period id="p0" duration="PT10S">"#, r#"<Period id="p0" start="PT0S">"#)
                .replace(
                    "</Period>",
                    r#"</Period><Period id="p1" start="PT6S"><AdaptationSet id="0" contentType="video" mimeType="video/mp4" codecs="avc1.64001e"><SegmentTemplate timescale="1000" duration="1000" media="t-$RepresentationID$-$Number$.m4s"/><Representation id="0" bandwidth="1000"/></AdaptationSet></Period><Period id="p2" start="PT4S"><AdaptationSet id="0" contentType="video" mimeType="video/mp4" codecs="avc1.64001e"><SegmentTemplate timescale="1000" duration="1000" media="u-$RepresentationID$-$Number$.m4s"/><Representation id="0" bandwidth="1000"/></AdaptationSet></Period>"#,
                ),
            "dash-period-overlap",
            "Period[2]".into(),
        ),
    ];
    for (text, id, path) in cases {
        let f = checked(&text);
        assert_eq!(summary(&f), vec![(id, path.clone())], "{id} {path}\n{text}");
        let sev = f[0].severity;
        let expected = match id {
            "dash-bandwidth-duplicate" => Severity::Info,
            "dash-segment-too-long"
            | "dash-adaptationset-mixed"
            | "dash-period-gap"
            | "dash-period-sum-mismatch"
            | "dash-period-empty"
            | "dash-event-id-conflict"
            | "dash-event-after-period"
            | "dash-segment-duration-deviation"
            | "dash-representation-duration-mismatch"
            | "dash-segment-count-mismatch"
            | "dash-bitstream-switching-incompatible" => Severity::Warning,
            _ => Severity::Error,
        };
        assert_eq!(sev, expected, "{id}");
        if id == "dash-segment-too-long" {
            // Le 1er segment, numéroté depuis `@startNumber` (1 par défaut).
            assert_eq!(param(&f[0], "segment"), Param::UInt(1));
        }
        if id == "dash-segment-duration-deviation" {
            assert_eq!(param(&f[0], "segment"), Param::UInt(2));
        }
        if id == "dash-segment-count-mismatch" {
            assert_eq!(param(&f[0], "count"), Param::UInt(4));
            assert_eq!(param(&f[0], "reference"), Param::UInt(5));
        }
    }
}

/// Les MPD propres du corpus ne lèvent aucun constat de lecture (le MPD `FFmpeg` ordinaire ne
/// lève plus `dash-unknown-element`) ni aucun message des contrôles de structure, Period,
/// adressage, timeline, cohérence et profil (`dash_list` déclare `isoff-main`, Ruling 11).
#[covers("DASH.CHECK.02")]
#[covers("DASH.CHECK.04")]
#[covers("DASH.CHECK.10")]
#[covers("DASH.PERIOD.02")]
#[test]
fn clean_corpus_no_findings() {
    for name in [
        "dash_template_number",
        "dash_template_time",
        "dash_timeline_number",
        "dash_list",
        "dash_single_file",
        "dash_multiperiod",
    ] {
        let (parsed, f) = run(&corpus_mpd(name));
        assert!(parsed.is_empty(), "{name} : {:?}", summary(&parsed));
        let bad: Vec<_> = f
            .iter()
            .filter(|f| {
                [
                    sub::MPD,
                    sub::PERIOD,
                    sub::ADDRESSING,
                    sub::TIMELINE,
                    sub::DECLARED,
                    sub::PROFILE,
                ]
                .contains(&f.sub_family)
            })
            .collect();
        assert!(bad.is_empty(), "{name} : {:?}", summary(&f));
    }
}

/// Attributs qui changent les segments désignés et ne sont pas lus : dits, une fois par
/// déclaration.
#[covers("DASH.CHECK.02")]
#[test]
fn unread_segment_attributes_are_said() {
    let of = |text: &str| {
        let ignored = run(text).0.into_iter();
        ignored
            .filter(|f| f.def.id == "dash-attribute-ignored")
            .map(|f| {
                assert_eq!(
                    (f.severity, f.sub_family),
                    (Severity::Info, sub::ADDRESSING)
                );
                (txt(&f, "attribute"), f.pos.path.0.clone())
            })
            .collect::<Vec<_>>()
    };
    let template = "Period[0]/AdaptationSet[0]/SegmentTemplate[0]";
    assert_eq!(
        of(&CLEAN.replace(r#"duration="2000""#, r#"duration="2000" endNumber="3""#)),
        [(
            "SegmentTemplate@endNumber".to_owned(),
            format!("{template}@endNumber")
        )]
    );
    let entries = r#"<S t="0" n="7" d="180000"/><S n="9" k="2" d="180000" r="3"/>"#;
    let s = |name| {
        (
            format!("S@{name}"),
            format!("{template}/SegmentTimeline[0]/S@{name}"),
        )
    };
    assert_eq!(of(&timeline(entries)), [s("n"), s("k")]);
    assert_eq!(of(&CLEAN).len(), 0);
}

/// `InbandEventStream` sans `@schemeIdUri` : attribut requis absent.
#[covers("DASH.CHECK.02")]
#[test]
fn inband_stream_without_scheme() {
    let f = checked(
        &CLEAN
            .replace(
                "<SegmentTemplate",
                r#"<InbandEventStream value="1"/><SegmentTemplate"#,
            )
            .replace(
                r#"<Representation id="1" bandwidth="2000"/>"#,
                r#"<Representation id="1" bandwidth="2000"><InbandEventStream schemeIdUri="urn:x"/><InbandEventStream/></Representation>"#,
            ),
    );
    let set = "Period[0]/AdaptationSet[0]";
    assert_eq!(
        summary(&f),
        [
            format!("{set}/InbandEventStream[0]@schemeIdUri"),
            format!("{set}/Representation[1]/InbandEventStream[1]@schemeIdUri"),
        ]
        .map(|path| ("dash-missing-attribute", path))
    );
    assert_eq!(txt(&f[0], "attribute"), "InbandEventStream@schemeIdUri");
}

/// Sous-titres en un seul fichier texte sous un profil à segments : aucune règle enfreinte ; la même
/// Representation en vidéo en enfreint une.
#[covers("DASH.PROFILE.01")]
#[test]
fn profile_rules_are_for_audio_and_video() {
    let text = |kind: &str| {
        CLEAN.replace(
            "</AdaptationSet>",
            &format!(
                r#"</AdaptationSet><AdaptationSet contentType="{kind}" mimeType="text/vtt"><Representation id="t" bandwidth="1"><BaseURL>t.vtt</BaseURL></Representation></AdaptationSet>"#
            ),
        )
    };
    assert_eq!(summary(&checked(&text("text"))), []);
    let ids: Vec<_> = checked(&text("video")).iter().map(|f| f.def.id).collect();
    assert_eq!(ids, ["dash-profile-violation"]);
}

/// Deux Period qui se suivent, la 2e commençant à `start` ; la présentation dure `total`.
fn two_periods(first: &str, start: &str, total: &str) -> String {
    CLEAN
        .replace(
            r#"<Period id="p0" duration="PT10S">"#,
            &format!(r#"<Period id="p0" duration="{first}">"#),
        )
        .replace(
            r#"mediaPresentationDuration="PT10S""#,
            &format!(r#"mediaPresentationDuration="{total}""#),
        )
        .replace(
            "</Period>",
            &format!(
                r#"</Period><Period id="p1" start="{start}" duration="PT4S"><AdaptationSet id="0" contentType="video" mimeType="video/mp4" codecs="avc1.64001e"><SegmentTemplate timescale="1000" duration="1000" media="t-$RepresentationID$-$Number$.m4s"/><Representation id="0" bandwidth="1000"/></AdaptationSet></Period>"#
            ),
        )
}

/// Une fin de Period écrite à la milliseconde près (`ffmpeg`, packagers à échelle 90 kHz) n'est ni un
/// recouvrement, ni un trou, ni une somme fausse : 1 ms d'écart est admise, 2 ms sont dites.
#[covers("DASH.PERIOD.02")]
#[test]
fn period_bounds_admit_their_rounding() {
    let of = |first, start, total| -> Vec<_> {
        let f = checked(&two_periods(first, start, total));
        f.iter().map(|f| f.def.id).collect()
    };
    let ids = [
        // (1re durée, début de la 2e, durée totale, constats)
        ("PT6.006S", "PT6.005333S", "PT10.005333S", vec![]),
        ("PT6.005333S", "PT6.006S", "PT10.006S", vec![]),
        ("PT6S", "PT6S", "PT10.000667S", vec![]),
        ("PT6S", "PT6S", "PT9.999S", vec![]),
        ("PT6.002S", "PT6S", "PT10S", vec!["dash-period-overlap"]),
        ("PT6S", "PT6.002S", "PT10.002S", vec!["dash-period-gap"]),
        (
            "PT6S",
            "PT6S",
            "PT10.002S",
            vec!["dash-period-sum-mismatch"],
        ),
        ("PT6S", "PT6S", "PT9.998S", vec!["dash-period-sum-mismatch"]),
    ];
    // Débuts déduits : chaque durée arrondie ajoute son écart.
    let chain = |start: &str| {
        let sets = CLEAN.find("<AdaptationSet").unwrap()..CLEAN.find("</Period>").unwrap();
        let sets = &CLEAN[sets].replace(r#"duration="2000""#, r#"duration="1000""#);
        let one = |k: u32| {
            let start = if k == 3 { start } else { "" };
            format!(r#"<Period id="p{k}" {start} duration="PT2.0005S">{sets}</Period>"#)
        };
        let from = CLEAN.find("<Period").unwrap();
        let head = CLEAN[..from].replace("PT10S", "PT8S");
        let all: String = (0..4).map(one).collect();
        let f = checked(&format!("{head}{all}</MPD>"));
        f.iter().map(|f| f.def.id).collect::<Vec<_>>()
    };
    assert_eq!(chain(""), [""; 0]);
    let last = r#"start="PT6.0015S""#;
    let short = chain(last);
    assert_eq!(short, ["dash-period-sum-mismatch"]);
    let mut wrong = Vec::new();
    for (first, start, total, expected) in ids {
        let got = of(first, start, total);
        if got != expected {
            wrong.push((first, start, total, got));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn timeline(entries: &str) -> String {
    CLEAN.replace(
        r#"<SegmentTemplate timescale="1000" duration="2000" media="s-$RepresentationID$-$Number$.m4s" initialization="i-$RepresentationID$.m4s"/>"#,
        &format!(
            r#"<SegmentTemplate timescale="90000" startNumber="1846" media="s-$RepresentationID$-$Number$.m4s"><SegmentTimeline>{entries}</SegmentTimeline></SegmentTemplate>"#
        ),
    )
}

/// Élément modélisé placé à un niveau non lu : constat de placement, jamais de silence
/// (Ruling 12) ; `EssentialProperty` signalé avec son schéma ; placements valides non lus
/// (`AudioChannelConfiguration` d'un `AdaptationSet`, `SupplementalProperty` d'une
/// Representation) tolérés sans constat ; `S` sans `@d` : `dash-missing-attribute`.
#[covers("DASH.CHECK.02")]
#[covers("DASH.ENC.01")]
#[test]
fn placement_and_essential_property() {
    let (p, _) = run(&CLEAN.replace(
        "<AdaptationSet",
        r#"<ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc"/><InbandEventStream schemeIdUri="urn:x"/><AdaptationSet"#,
    ));
    assert_eq!(
        summary(&p),
        vec![
            (
                "dash-element-misplaced",
                "Period[0]/ContentProtection[0]".to_owned()
            ),
            (
                "dash-element-misplaced",
                "Period[0]/InbandEventStream[0]".to_owned()
            ),
        ]
    );
    assert_eq!(txt(&p[0], "element"), "ContentProtection");
    assert_eq!(txt(&p[0], "parent"), "Period");
    assert_eq!(p[0].severity, Severity::Warning);
    assert_eq!(p[0].sub_family, sub::MPD);

    let (p, c) = run(&CLEAN.replace(
        r#"<Representation id="1" bandwidth="2000"/>"#,
        r#"<Representation id="1" bandwidth="2000"><EssentialProperty schemeIdUri="http://dashif.org/guidelines/trickmode" value="1"/><SupplementalProperty schemeIdUri="urn:y"/></Representation>"#,
    ).replace(
        "<SegmentTemplate",
        r#"<AudioChannelConfiguration schemeIdUri="urn:mpeg:dash:23003:3:audio_channel_configuration:2011" value="2"/><SegmentTemplate"#,
    ));
    assert!(c.is_empty(), "{:?}", summary(&c));
    assert_eq!(
        summary(&p),
        vec![(
            "dash-essential-property",
            "Period[0]/AdaptationSet[0]/Representation[1]/EssentialProperty[0]".to_owned()
        )]
    );
    assert_eq!(
        txt(&p[0], "scheme"),
        "http://dashif.org/guidelines/trickmode"
    );
    assert_eq!(p[0].severity, Severity::Info);

    let (p, _) = run(&timeline(r#"<S t="0" d="270000"/><S r="1"/>"#));
    let missing: Vec<_> = p
        .iter()
        .filter(|f| f.def.id == "dash-missing-attribute")
        .collect();
    assert_eq!(missing.len(), 1, "{:?}", summary(&p));
    assert_eq!(txt(missing[0], "attribute"), "S@d");
    assert_eq!(missing[0].severity, Severity::Error);
    assert!(!p.iter().any(|f| f.def.id == "dash-malformed-attribute"));
}

/// `avc1` et `avc3` (ou `hvc1` et `hev1`) : même famille de codec.
#[covers("DASH.CHECK.10")]
#[test]
fn codec_family_normalised() {
    let f = checked(&CLEAN.replace(
        r#"<Representation id="1" bandwidth="2000"/>"#,
        r#"<Representation id="1" bandwidth="2000" codecs="avc3.64001f"/>"#,
    ));
    assert!(f.is_empty(), "{:?}", summary(&f));
}

#[covers("DASH.CHECK.03")]
#[test]
fn timeline_gap_cites_segment() {
    // Segments 1846 et 1847 de 3 s, puis 3 600 ticks de trou avant 1848.
    let f = checked(&timeline(
        r#"<S t="0" d="270000" r="1"/><S t="543600" d="270000"/><S d="80400"/>"#,
    ));
    assert_eq!(f.len(), 1, "{:?}", summary(&f));
    assert_eq!(f[0].def.id, "dash-timeline-gap");
    assert_eq!(f[0].sub_family, sub::TIMELINE);
    assert_eq!(f[0].severity, Severity::Warning);
    assert_eq!(param(&f[0], "ticks"), Param::UInt(3600));
    assert_eq!(param(&f[0], "ms"), Param::UInt(40));
    assert_eq!(param(&f[0], "segment"), Param::UInt(1848));

    let f = checked(&timeline(r#"<S t="0" d="270000" r="2"/><S d="90000"/>"#));
    assert!(f.is_empty(), "{:?}", summary(&f));

    let f = checked(&timeline(
        r#"<S t="0" d="270000"/><S t="200000" d="270000"/><S d="230000"/>"#,
    ));
    assert_eq!(summary(&f).len(), 1);
    assert_eq!(f[0].def.id, "dash-timeline-overlap");

    let f = checked(&timeline(r#"<S t="0" d="270000" r="-2"/>"#));
    assert_eq!(f.len(), 1, "{:?}", summary(&f));
    assert_eq!(f[0].def.id, "dash-timeline-repeat-invalid");
    assert_eq!(f[0].severity, Severity::Error);

    let f = checked(&timeline(r#"<S t="0" d="270000" r="-1"/><S d="1"/>"#));
    assert_eq!(f[0].def.id, "dash-timeline-repeat-invalid");

    let f = checked(&timeline(r#"<S t="0" d="0"/>"#));
    assert!(
        f.iter()
            .any(|f| f.def.id == "dash-malformed-attribute" && txt(f, "reason") == "zero")
    );

    // Avant presentationTimeOffset ; au-delà de la fin de la Period (10 s).
    let f = checked(&timeline(r#"<S t="0" d="900000"/>"#).replace(
        r#"startNumber="1846""#,
        r#"startNumber="1846" presentationTimeOffset="90000""#,
    ));
    assert!(
        f.iter()
            .any(|f| f.def.id == "dash-timeline-outside-period"
                && txt(f, "where") == "before_offset"),
        "{:?}",
        summary(&f)
    );
    let f = checked(&timeline(r#"<S t="0" d="270000" r="5"/>"#));
    assert!(
        f.iter()
            .any(|f| f.def.id == "dash-timeline-outside-period" && txt(f, "where") == "after_end"),
        "{:?}",
        summary(&f)
    );
}

#[covers("DASH.PROFILE.01")]
#[test]
fn profile_on_demand_and_live() {
    let od = corpus_mpd("dash_single_file");
    assert!(checked(&od).iter().all(|f| f.sub_family != sub::PROFILE));
    let as_live = od.replace("isoff-on-demand:2011", "isoff-live:2011");
    let f: Vec<_> = checked(&as_live)
        .into_iter()
        .filter(|f| f.def.id == "dash-profile-violation")
        .collect();
    assert_ne!(f.len(), 0);
    assert_eq!(f[0].severity, Severity::Warning);
    assert_eq!(txt(&f[0], "profile"), "isoff-live");
    assert_eq!(txt(&f[0], "rule"), "segment_template");

    let f = checked(&CLEAN.replace("isoff-live:2011", "isoff-foo:2011"));
    assert_eq!(f.len(), 1, "{:?}", summary(&f));
    assert_eq!(f[0].def.id, "dash-profile-unknown");
    assert_eq!(f[0].severity, Severity::Info);

    // Ancien espace de noms : accepté, avertissement de la sous-famille Profile (Ruling 9).
    let (p, c) = run(&CLEAN.replace(
        "urn:mpeg:dash:schema:mpd:2011",
        "urn:mpeg:DASH:schema:MPD:2011",
    ));
    assert!(c.is_empty(), "{:?}", summary(&c));
    assert!(ma_dash::is_mpd(
        br#"<MPD xmlns="urn:mpeg:DASH:schema:MPD:2011">"#
    ));
    assert_eq!(
        summary(&p),
        vec![("dash-namespace-legacy", "MPD".to_owned())]
    );
    assert_eq!(p[0].sub_family, sub::PROFILE);
    assert_eq!(p[0].severity, Severity::Warning);
}

#[covers("DASH.CHECK.11")]
#[test]
fn xlink_info_no_request() {
    let text = CLEAN.replace(
        "</MPD>",
        r#"<Period xlink:href="http://remote/p.xml" xlink:actuate="onLoad"/></MPD>"#,
    );
    let (mpd, _) = parse(text.as_bytes(), &loc()).unwrap();
    assert_eq!(mpd.periods.len(), 2);
    assert_eq!(mpd.periods[0].adaptation_sets[0].representations.len(), 2);
    let f: Vec<_> = check(&mpd, &loc())
        .into_iter()
        .filter(|f| f.def.id == "dash-xlink-unresolved")
        .collect();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].severity, Severity::Info);
    assert_eq!(txt(&f[0], "href"), "http://remote/p.xml");
}

#[covers("DASH.LIVE.01")]
#[test]
fn dynamic_detected() {
    let f = checked(&corpus_mpd("dash_dynamic"));
    let live: Vec<_> = f.iter().filter(|f| f.def.id == "dash-live-mpd").collect();
    assert_eq!(live.len(), 1, "{:?}", summary(&f));
    assert_eq!(live[0].sub_family, sub::LIVE);
    assert_eq!(param(live[0], "minimum_update_period"), Param::UInt(2000));
    assert!(txt(live[0], "availability_start").ends_with('Z'));
    assert!(
        !checked(&corpus_mpd("dash_template_number"))
            .iter()
            .any(|f| f.def.id == "dash-live-mpd")
    );
}

#[covers("DASH.ENC.01")]
#[test]
fn protection_signalled() {
    let f: Vec<_> = checked(&corpus_mpd("dash_protected"))
        .into_iter()
        .filter(|f| f.def.id == "dash-protected")
        .collect();
    assert_ne!(f.len(), 0);
    let v = &f[0];
    assert_eq!(v.pos.path.0, "Period[0]/AdaptationSet[0]");
    assert_eq!(v.sub_family, sub::PROTECTION);
    assert_eq!(txt(v, "scheme"), "urn:mpeg:dash:mp4protection:2011");
    assert_eq!(txt(v, "value"), "cenc");
    assert_eq!(txt(v, "kid"), "01234567-89ab-cdef-0123-456789abcdef");
    let systems = txt(v, "systems");
    assert!(
        systems.contains("edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"),
        "{systems}"
    );
    assert!(
        systems.contains("9a04f079-9840-4286-ab92-e65be0885f95"),
        "{systems}"
    );

    let (mpd, _) = parse(corpus_mpd("dash_protected").as_bytes(), &loc()).unwrap();
    let cps = &mpd.periods[0].adaptation_sets[0].content_protection;
    assert!(cps.iter().any(|c| c.pssh_system_ids
        == vec![drm_system_of_uuid("edef8ba9-79d6-4ace-a3c8-27dcd51d21ed").unwrap()]));
    assert_eq!(
        drm_system_of_uuid("urn:uuid:9A04F079-9840-4286-AB92-E65BE0885F95"),
        drm_system_of_uuid("9a04f07998404286ab92e65be0885f95")
    );
    assert_eq!(drm_system_of_uuid("zz"), None);
}

#[covers("DASH.CHECK.10")]
#[test]
fn iop_rules_listed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    for id in [
        "dash-adaptationset-mixed",
        "dash-segment-duration-deviation",
        "dash-bitstream-switching-incompatible",
        "dash-emsg-undeclared",
    ] {
        assert!(IOP_RULES.contains(&id), "{id}");
    }
    for id in IOP_RULES {
        assert!(messages::MESSAGES.iter().any(|m| m.id == *id), "{id}");
        for lang in ["fr", "en"] {
            let ftl = std::fs::read_to_string(root.join(lang).join("engine.ftl")).unwrap();
            let mut lines = ftl
                .lines()
                .skip_while(|l| !l.starts_with(&format!("{id} =")));
            let first = lines.next().unwrap();
            // Texte rendu par défaut : la ligne elle-même, ou la variante par défaut (`*[`).
            let text = if first.trim_end().ends_with("->") {
                lines
                    .take_while(|l| !l.starts_with('}'))
                    .find(|l| l.trim_start().starts_with("*["))
                    .unwrap()
                    .to_owned()
            } else {
                first.to_owned()
            };
            assert!(
                text.trim_end().ends_with("(DASH-IF IOP)"),
                "{lang} {id} : {text}"
            );
        }
    }
}

#[test]
fn findings_capped_and_no_panic() {
    // 3 000 Representations sans @bandwidth : au plus MAX_FINDINGS_PER_MESSAGE constats.
    let reps = (0..3000).fold(String::new(), |mut acc, i| {
        let _ = write!(acc, r#"<Representation id="r{i}"/>"#);
        acc
    });
    let text = CLEAN.replace(r#"<Representation id="0" bandwidth="1000"/>"#, &reps);
    let f = checked(&text);
    let n = f
        .iter()
        .filter(|f| f.def.id == "dash-missing-attribute")
        .count();
    assert_eq!(n, ma_dash::MAX_FINDINGS_PER_MESSAGE);
    assert!(f.iter().any(|f| f.def.id == "dash-findings-capped"));
    // Valeurs extrêmes : aucune panique.
    let _ = checked(&timeline(&format!(
        r#"<S t="{m}" d="{m}" r="{m}"/><S d="{m}"/>"#,
        m = u64::MAX
    )));
}

/// Fenêtre d'un direct à `$Number$` sans timeline, horloge injectée : `d` = 2 s,
/// `availabilityStartTime` = `now − 100 s`, `timeShiftBufferDepth` = 30 s, `startNumber` 1 →
/// 36..=50 ; `dash-live-window` cite l'heure de calcul.
#[covers("DASH.LIVE.01")]
#[test]
fn window_from_clock() {
    let text = fixture("live_number.mpd");
    let (mpd, _) = parse(text.as_bytes(), &loc()).unwrap();
    let rep = RepRef {
        period: 0,
        set: 0,
        rep: 0,
    };
    let now = parse_datetime("2026-01-01T00:01:40Z").unwrap();
    let w = live_window(&mpd, rep, now).unwrap();
    assert_eq!((w.numbers.clone(), w.capped), (36..51, false));
    let f = &w.finding;
    assert_eq!(f.def.id, "dash-live-window");
    assert_eq!(f.severity, Severity::Info);
    assert_eq!(f.sub_family, sub::LIVE);
    assert_eq!(f.pos.path.0, "Period[0]/AdaptationSet[0]/Representation[0]");
    assert_eq!(txt(f, "now"), "2026-01-01T00:01:40Z");
    assert_eq!(param(f, "first"), Param::UInt(36));
    assert_eq!(param(f, "last"), Param::UInt(50));

    // Sans timeShiftBufferDepth : depuis startNumber ; avant le début : pas de fenêtre.
    let (mpd2, _) = parse(
        text.replace(r#" timeShiftBufferDepth="PT30S""#, "")
            .as_bytes(),
        &loc(),
    )
    .unwrap();
    let w = live_window(&mpd2, rep, now).unwrap();
    assert_eq!(w.numbers, 1..51);
    // Horloge en retard, ou Period pas commencée : fenêtre vide, et dite.
    let early = parse_datetime("2025-12-31T23:59:00Z").unwrap();
    let w = live_window(&mpd, rep, early).unwrap();
    assert!(w.numbers.is_empty() && !w.capped);
    assert_eq!(w.finding.def.id, "dash-live-window-empty");
    assert_eq!(w.finding.severity, Severity::Info);
    assert_eq!(txt(&w.finding, "now"), "2025-12-31T23:59:00Z");
    assert_eq!(txt(&w.finding, "reason"), "none");
    // MPD statique, timeline ou rang inconnu : pas de fenêtre.
    let (stat, _) = parse(CLEAN.as_bytes(), &loc()).unwrap();
    assert!(live_window(&stat, rep, now).is_none());
    assert!(
        live_window(
            &mpd,
            RepRef {
                period: 0,
                set: 0,
                rep: 9
            },
            now
        )
        .is_none()
    );
    // Sans `timeShiftBufferDepth`, une longue diffusion est bornée à ses derniers segments.
    let far = parse_datetime("9999-12-31T23:59:59Z").unwrap();
    let w = live_window(&mpd2, rep, far).unwrap();
    assert!(w.capped);
    assert_eq!(
        w.numbers.end - w.numbers.start,
        ma_dash::MAX_SEGMENTS_PER_REPRESENTATION
    );
    // Valeurs extrêmes : aucune panique.
    assert!(live_window(&mpd, rep, far).is_some());
    for unix_ns in [i128::MIN, i128::MAX] {
        assert!(live_window(&mpd, rep, ma_dash::DateTime { unix_ns }).is_some());
    }
}

/// Numéros d'une fenêtre, et `(numéro, $Time$)` de ses segments extrêmes.
type Window = (std::ops::Range<u64>, Vec<(u64, u64)>);

/// Timeline qui finit par `S r="-1"`, à l'heure `now` : numéros, `(numéro, $Time$)` du 1er et du
/// dernier segment, tous calculables ; `None` : pas de fenêtre.
fn open_timeline(entries: &str, edits: &[(&str, &str)], now: &str) -> Option<Window> {
    let mut mpd = fixture("live_number.mpd").replace("PT30S", "PT60S").replace(
        r#"<SegmentTemplate timescale="1000" duration="2000" startNumber="1" media="s-$RepresentationID$-$Number$.m4s" initialization="i-$RepresentationID$.m4s"/>"#,
        &format!(
            r#"<SegmentTemplate timescale="1000" startNumber="5" media="s-$Number$-$Time$.m4s"><SegmentTimeline>{entries}</SegmentTimeline></SegmentTemplate>"#
        ),
    );
    for (from, to) in edits {
        assert!(mpd.contains(from), "{from}");
        mpd = mpd.replace(from, to);
    }
    let (mpd, _) = parse(mpd.as_bytes(), &loc()).unwrap();
    let rep = RepRef {
        period: 0,
        set: 0,
        rep: 0,
    };
    let all = ma_dash::segments(&mpd, rep, &loc()).unwrap();
    let now = parse_datetime(now).unwrap();
    let (segs, w) = ma_dash::live_segments(&mpd, rep, all.clone(), now);
    let Some(w) = w else {
        assert_eq!(segs.len(), all.len());
        return None;
    };
    assert_eq!(segs.len(), w.numbers.end - w.numbers.start);
    assert_eq!(segs.iter().count() as u64, segs.len());
    let ends = segs.get(0).into_iter().chain(segs.iter().last());
    let ends = ends.map(|s| (s.number.unwrap(), s.time.unwrap()));
    Some((w.numbers, ends.collect()))
}

/// Timeline qui finit par une suite sans fin : ses segments disponibles sont comptés à l'heure
/// donnée, comme ceux d'un modèle à `@duration`.
#[covers("DASH.LIVE.01")]
#[covers("DASH.SEG.02")]
#[test]
fn window_of_an_open_timeline() {
    let hour = "2026-01-01T01:00:00Z";
    let open = r#"<S t="0" d="2000" r="-1"/>"#;
    // 1 800 segments publiés, les 30 derniers gardés.
    assert_eq!(
        open_timeline(open, &[], hour),
        Some((1775..1805, vec![(1775, 3_540_000), (1804, 3_598_000)]))
    );
    // `S` précédents, plus anciens que la fenêtre : écartés ; entiers tant qu'elle les atteint.
    let mixed = r#"<S t="0" d="4000" r="2"/><S d="2000" r="-1"/>"#;
    assert_eq!(
        open_timeline(mixed, &[], hour),
        Some((1772..1802, vec![(1772, 3_540_000), (1801, 3_598_000)]))
    );
    assert_eq!(
        open_timeline(mixed, &[], "2026-01-01T00:00:21Z"),
        Some((5..12, vec![(5, 0), (11, 18_000)]))
    );
    // Rien de la suite n'est publié : les `S` précédents seuls.
    assert_eq!(
        open_timeline(mixed, &[], "2026-01-01T00:00:13Z"),
        Some((5..8, vec![(5, 0), (7, 8_000)]))
    );
    // `presentationTimeOffset` : le début de la Period n'est pas l'instant 0 du média.
    let offset = [(
        r#"startNumber="5""#,
        r#"startNumber="5" presentationTimeOffset="100000""#,
    )];
    assert_eq!(
        open_timeline(r#"<S t="100000" d="2000" r="-1"/>"#, &offset, hour),
        Some((1775..1805, vec![(1775, 3_640_000), (1804, 3_698_000)]))
    );
    // Period finie : jusqu'à sa fin, puis plus rien.
    let closed = [(r#"start="PT0S""#, r#"start="PT0S" duration="PT3599S""#)];
    let tail = |now| open_timeline(open, &closed, now).map(|w| w.0);
    assert_eq!(tail(hour), Some(1775..1805));
    assert_eq!(tail("2026-01-01T01:00:50Z"), Some(1800..1805));
    assert_eq!(tail("2026-01-01T02:00:00Z"), Some(1805..1805));
    // Horloge en retard : aucun segment.
    let early = open_timeline(open, &[], "2025-12-31T23:00:00Z");
    assert_eq!(early, Some((5..5, vec![])));
    // Sans profondeur, longue diffusion : les derniers segments, bornés.
    let deep = [(r#" timeShiftBufferDepth="PT60S""#, "")];
    let (numbers, _) = open_timeline(open, &deep, "2027-01-01T00:00:00Z").unwrap();
    assert_eq!(
        numbers.end - numbers.start,
        ma_dash::MAX_SEGMENTS_PER_REPRESENTATION
    );
    // Hors du cas : timeline bornée, sans `availabilityStartTime`.
    assert_eq!(
        open_timeline(r#"<S t="0" d="2000" r="9"/>"#, &[], hour),
        None
    );
    let undated = [(r#"availabilityStartTime="2026-01-01T00:00:00Z""#, "")];
    assert_eq!(open_timeline(open, &undated, hour), None);
    // Valeurs extrêmes : aucune panique.
    let last = format!(r#"<S t="{m}" d="{m}" r="-1"/>"#, m = u64::MAX);
    for s in [last.as_str(), r#"<S t="0" d="1" r="-1"/>"#] {
        let _ = open_timeline(s, &deep, "9999-12-31T23:59:59Z");
    }
}

/// Une Period finie borne sa fenêtre ; durée de segment sans nombre entier de nanosecondes, depuis
/// 1970 : aucune dérive ; `$Time$` à durée fixe : même fenêtre.
#[covers("DASH.LIVE.01")]
#[test]
fn window_of_a_finished_period_and_exact_count() {
    let text = fixture("live_number.mpd");
    let rep = RepRef {
        period: 0,
        set: 0,
        rep: 0,
    };
    let window = |from: &str, to: &str, now: &str| {
        let (mpd, _) = parse(text.replace(from, to).as_bytes(), &loc()).unwrap();
        live_window(&mpd, rep, parse_datetime(now).unwrap())
            .unwrap()
            .numbers
    };
    // 40 segments en 80 s : à 100 s, il en reste 5 des 15 de la fenêtre ; à 111 s, aucun.
    let ended = r#"start="PT0S" duration="PT80S""#;
    let start = r#"start="PT0S""#;
    assert_eq!(window(start, ended, "2026-01-01T00:01:40Z"), 36..41);
    assert!(window(start, ended, "2026-01-01T00:01:51Z").is_empty());
    // Profondeur de 5 s pour des segments de 2 s : 3 segments, le plus ancien encore dû en partie.
    let depth = |d: &str| window("PT30S", d, "2026-01-01T00:01:40Z");
    assert_eq!(depth("PT5S"), 48..51);
    assert_eq!((depth("PT4S"), depth("PT4.001S")), (49..51, 48..51));
    assert_eq!((depth("PT0S"), depth("PT1S")), (50..51, 50..51));
    let numbers = window("$Number$", "$Time$", "2026-01-01T00:01:40Z");
    assert_eq!(numbers, 36..51);
    // Segments de 1/3 s depuis 1970.
    let (mpd, _) = parse(
        text.replace(
            r#"timescale="1000" duration="2000""#,
            r#"timescale="3" duration="1""#,
        )
        .replace("2026-01-01T00:00:00Z", "1970-01-01T00:00:00Z")
        .as_bytes(),
        &loc(),
    )
    .unwrap();
    let now = parse_datetime("2026-01-01T00:00:00Z").unwrap();
    let w = live_window(&mpd, rep, now).unwrap();
    let secs = u64::try_from(now.unix_ns / 1_000_000_000).unwrap();
    assert_eq!(w.numbers, secs * 3 - 89..secs * 3 + 1);
}

/// Protection et événements déclarés sous `SubRepresentation` ou `ContentComponent` : lus et
/// rangés dans la Representation ou l'`AdaptationSet` qui les porte, jamais sautés en silence
/// (DASH.ENC.01 ne manque aucune protection déclarée, Ruling 13 O1).
#[covers("DASH.ENC.01")]
#[test]
fn protection_under_sub_elements_is_read() {
    let cp = r#"<ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc"/>"#;
    let text = CLEAN
        .replace(
            r#"<Representation id="1" bandwidth="2000"/>"#,
            &format!(
                r#"<Representation id="1" bandwidth="2000"><SubRepresentation level="0" bandwidth="100">{cp}<InbandEventStream schemeIdUri="urn:x"/><Role schemeIdUri="urn:y"/></SubRepresentation></Representation>"#
            ),
        )
        .replace(
            "<SegmentTemplate",
            &format!(
                r#"<ContentComponent id="1" contentType="video">{cp}<InbandEventStream schemeIdUri="urn:w"/></ContentComponent><SegmentTemplate"#
            ),
        );
    let (mpd, parsed) = parse(text.as_bytes(), &loc()).unwrap();
    assert!(parsed.is_empty(), "{:?}", summary(&parsed));
    let a = &mpd.periods[0].adaptation_sets[0];
    assert_eq!(a.content_protection.len(), 1);
    assert_eq!(a.inband_event_streams.len(), 1);
    assert_eq!(
        a.inband_event_streams[0].pos.path.0,
        "Period[0]/AdaptationSet[0]/ContentComponent[0]/InbandEventStream[0]"
    );
    assert_eq!(
        a.content_protection[0].pos.path.0,
        "Period[0]/AdaptationSet[0]/ContentComponent[0]/ContentProtection[0]"
    );
    let r = &a.representations[1];
    assert_eq!(r.content_protection.len(), 1);
    assert_eq!(
        r.content_protection[0].pos.path.0,
        "Period[0]/AdaptationSet[0]/Representation[1]/SubRepresentation[0]/ContentProtection[0]"
    );
    assert_eq!(r.inband_event_streams.len(), 1);
    let c = check(&mpd, &loc());
    let protected: Vec<_> = c
        .iter()
        .filter(|f| f.def.id == "dash-protected")
        .map(|f| f.pos.path.0.as_str())
        .collect();
    assert_eq!(
        protected,
        [
            "Period[0]/AdaptationSet[0]",
            "Period[0]/AdaptationSet[0]/Representation[1]"
        ]
    );
}

/// `ProducerReferenceTime`, `Resync`, `OutputProtection` : connus, non modélisés, sans constat
/// (Ruling 13 O2).
#[test]
fn known_unmodelled_elements_are_silent() {
    let text = CLEAN.replace(
        "<SegmentTemplate",
        r#"<ProducerReferenceTime id="0" presentationTime="0"/><Resync type="0"/><OutputProtection schemeIdUri="urn:z"/><SegmentTemplate"#,
    );
    let (p, c) = run(&text);
    assert!(p.is_empty(), "{:?}", summary(&p));
    assert!(c.is_empty(), "{:?}", summary(&c));
}

/// Representation sans information de segment dont le fichier unique est désigné par la
/// `BaseURL` de son `AdaptationSet` (une seule Representation) : URL résolue, aucun
/// `dash-no-segment-info` (Ruling 13 N1). Sans aucune `BaseURL` : le constat reste.
#[covers("DASH.CHECK.02")]
#[test]
fn single_file_base_url_on_adaptation_set() {
    let single = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011" type="static" mediaPresentationDuration="PT10S" minBufferTime="PT2S">
<Period id="p0" duration="PT10S">
<AdaptationSet id="0" contentType="audio" mimeType="audio/mp4" codecs="mp4a.40.2">
<BaseURL>audio.mp4</BaseURL>
<Representation id="0" bandwidth="128000"/>
</AdaptationSet>
</Period>
</MPD>"#;
    let c = checked(single);
    assert!(
        !c.iter().any(|f| f.def.id == "dash-no-segment-info"),
        "{:?}",
        summary(&c)
    );
    let none = single.replace("<BaseURL>audio.mp4</BaseURL>\n", "");
    let c = checked(&none);
    assert!(
        c.iter().any(|f| f.def.id == "dash-no-segment-info"),
        "{:?}",
        summary(&c)
    );
    let dir = single.replace("audio.mp4", "audio/");
    let c = checked(&dir);
    assert!(
        c.iter().any(|f| f.def.id == "dash-no-segment-info"),
        "{:?}",
        summary(&c)
    );
}

/// `check` annulable entre deux Representations (revue T6) : le rappel est consulté une fois
/// par Representation dans chacune des deux passes (contrôles, puis durées) ; levé après la 5e
/// ou la 150e consultation, le contrôle s'arrête à la suivante. Une timeline partagée n'est
/// examinée qu'une fois.
#[covers("DASH.CHECK.02")]
#[test]
fn check_cancellable_between_representations() {
    let reps = (0..100).fold(String::new(), |mut acc, i| {
        let _ = write!(
            acc,
            r#"<Representation id="r{i}" bandwidth="{}"/>"#,
            1000 + i
        );
        acc
    });
    let text = timeline(r#"<S t="0" d="270000" r="2"/>"#)
        .replace(r#"<Representation id="0" bandwidth="1000"/>"#, &reps)
        .replace(r#"<Representation id="1" bandwidth="2000"/>"#, "");
    let (mpd, _) = parse(text.as_bytes(), &loc()).unwrap();
    for stop in [5u32, 150] {
        let mut calls = 0u32;
        let out = check_cancellable(&mpd, &loc(), &mut || {
            calls += 1;
            calls > stop
        });
        assert!(out.is_none());
        assert_eq!(calls, stop + 1);
    }
    let mut calls = 0u32;
    let (_, work) = check_cancellable(&mpd, &loc(), &mut || {
        calls += 1;
        false
    })
    .unwrap();
    assert_eq!(calls, 200);
    assert_eq!(work.timelines_checked, 1);
    assert_eq!(work.prepared.timelines, 1);
}

/// `base_url_findings` annulable (re-revues T6 n° 2 et 3) : une consultation par Period, par
/// `AdaptationSet` et par Representation ; levé à mi-chemin, rien n'est rendu.
#[covers("DASH.CHECK.02")]
#[test]
fn base_url_findings_cancellable_between_representations() {
    let reps = (0..100).fold(String::new(), |mut acc, i| {
        let _ = write!(
            acc,
            r#"<Representation id="r{i}" bandwidth="{}"/>"#,
            1000 + i
        );
        acc
    });
    let text = CLEAN
        .replace(r#"<Representation id="0" bandwidth="1000"/>"#, &reps)
        .replace(r#"<Representation id="1" bandwidth="2000"/>"#, "");
    let (mpd, _) = parse(text.as_bytes(), &loc()).unwrap();
    let mut calls = 0u32;
    assert!(
        base_url_findings_cancellable(&mpd, &loc(), &mut || {
            calls += 1;
            calls > 50
        })
        .is_none()
    );
    assert_eq!(calls, 51);
    let mut calls = 0u32;
    let f = base_url_findings_cancellable(&mpd, &loc(), &mut || {
        calls += 1;
        false
    })
    .unwrap();
    // Une Period, un `AdaptationSet`, 100 Representations.
    assert_eq!(calls, 102);
    assert_eq!(f.len(), 0);

    // `AdaptationSet` vides portant une `BaseURL` courte (re-revue T6 n° 3) : consultation par
    // Period et par `AdaptationSet` aussi.
    let empty = (0..200).fold(String::new(), |mut acc, _| {
        acc.push_str("<AdaptationSet><BaseURL>a/</BaseURL></AdaptationSet>");
        acc
    });
    let text = CLEAN.replace(
        "<Period id=\"p0\" duration=\"PT10S\">",
        &format!("<Period id=\"p0\" duration=\"PT10S\"><BaseURL>http://h/p/</BaseURL>{empty}"),
    );
    let (mpd, _) = parse(text.as_bytes(), &loc()).unwrap();
    let mut calls = 0u32;
    assert!(
        base_url_findings_cancellable(&mpd, &loc(), &mut || {
            calls += 1;
            calls > 10
        })
        .is_none()
    );
    assert_eq!(calls, 11);
    let mut calls = 0u32;
    base_url_findings_cancellable(&mpd, &loc(), &mut || {
        calls += 1;
        false
    })
    .unwrap();
    // Period, 201 `AdaptationSet`, 2 Representations.
    assert_eq!(calls, 204);
}

/// Timeline partagée sous autant de décalages que de Representations (S23) : le travail total
/// des contrôles de timeline est borné par `MAX_TIMELINE_WORK` entrées.
#[covers("DASH.CHECK.02")]
#[test]
fn timeline_checks_bounded_across_pto_overrides() {
    let n: u64 = 150_000;
    let s = (0..n).fold(String::new(), |mut acc, i| {
        let _ = write!(acc, r#"<S t="{i}" d="1"/>"#);
        acc
    });
    let mpd_with = |over: &dyn Fn(u64) -> String| {
        let reps = (0..20).fold(String::new(), |mut acc, i| {
            let _ = write!(
                acc,
                r#"<Representation id="r{i}" bandwidth="1000"><SegmentTemplate {}/></Representation>"#,
                over(i)
            );
            acc
        });
        CLEAN.replace(
            r#"<SegmentTemplate timescale="1000" duration="2000" media="s-$RepresentationID$-$Number$.m4s" initialization="i-$RepresentationID$.m4s"/>"#,
            &format!(r#"<SegmentTemplate timescale="1000" media="s-$RepresentationID$-$Time$.m4s"><SegmentTimeline>{s}</SegmentTimeline></SegmentTemplate>"#),
        )
        .replace(r#"<Representation id="0" bandwidth="1000"/>"#, &reps)
        .replace(r#"<Representation id="1" bandwidth="2000"/>"#, "")
    };
    let budget = |f: &[Finding]| -> Vec<Finding> {
        f.iter()
            .filter(|f| f.def.id == "dash-check-budget")
            .cloned()
            .collect()
    };

    // Décalages distincts : la timeline est examinée une fois, le décalage jugé par
    // Representation en O(1) ; aucun budget consommé au-delà.
    let text = mpd_with(&|i| format!(r#"presentationTimeOffset="{i}""#));
    let (mpd, _) = parse(text.as_bytes(), &loc()).unwrap();
    let (f, work) = check_cancellable(&mpd, &loc(), &mut || false).unwrap();
    assert_eq!(work.timelines_checked, 1);
    assert_eq!(work.prepared.timelines, 1);
    assert!(budget(&f).is_empty(), "{:?}", summary(&f));
    // Le 1er S (t = 0) est avant le décalage des Representations r1 à r19 : un constat situé
    // sur ce S.
    assert_eq!(
        f.iter()
            .filter(|f| f.def.id == "dash-timeline-outside-period"
                && txt(f, "where") == "before_offset")
            .count(),
        1
    );

    // Échelles distinctes : budget épuisé après 13 examens ; les 7 Representations restantes
    // sont comptées dans un constat d'information unique, situé sur la racine.
    let text = mpd_with(&|i| format!(r#"timescale="{}""#, 1000 + i));
    let (mpd, _) = parse(text.as_bytes(), &loc()).unwrap();
    let (f, work) = check_cancellable(&mpd, &loc(), &mut || false).unwrap();
    assert_eq!(u64::from(work.timelines_checked), MAX_TIMELINE_WORK / n);
    let b = budget(&f);
    assert_eq!(b.len(), 1, "{:?}", summary(&f));
    assert_eq!(b[0].severity, Severity::Info);
    assert_eq!(b[0].pos.path, mpd.pos.path);
    assert_eq!(
        param(&b[0], "skipped"),
        Param::UInt(20 - MAX_TIMELINE_WORK / n)
    );
    assert_eq!(param(&b[0], "limit"), Param::UInt(MAX_TIMELINE_WORK));
}

/// Dernier `S` ouvert (`r="-1"`) jugé par Representation contre son décalage : seul `t = 9 s`
/// dans une Period de 10 s, un segment pour un décalage nul (le dernier, seul : pas d'écart à
/// `@duration`), trois pour un décalage de 4 s (écart de plus de 50 % à 5 s déclarées).
#[test]
fn open_final_run_judged_per_offset() {
    let text = CLEAN
        .replace(
            r#"<SegmentTemplate timescale="1000" duration="2000" media="s-$RepresentationID$-$Number$.m4s" initialization="i-$RepresentationID$.m4s"/>"#,
            r#"<SegmentTemplate timescale="1000" duration="5000" media="s-$RepresentationID$-$Number$.m4s"><SegmentTimeline><S t="9000" d="2000" r="-1"/></SegmentTimeline></SegmentTemplate>"#,
        )
        .replace(
            r#"<Representation id="1" bandwidth="2000"/>"#,
            r#"<Representation id="1" bandwidth="2000"><SegmentTemplate presentationTimeOffset="4000"/></Representation>"#,
        );
    let f = checked(&text);
    let dev: Vec<_> = f
        .iter()
        .filter(|f| f.def.id == "dash-segment-duration-deviation")
        .collect();
    assert_eq!(dev.len(), 1, "{:?}", summary(&f));
    assert!(
        dev[0].pos.path.0.contains("Representation[1]"),
        "{}",
        dev[0].pos.path.0
    );
}

/// Un direct ne liste que sa fenêtre : plus courte que sa Period sans que rien ne manque ; plus
/// longue, c'est un défaut comme ailleurs.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn live_window_shorter_than_its_period() {
    let of = |text: &str| {
        checked(text)
            .iter()
            .filter(|f| f.def.id == "dash-representation-duration-mismatch")
            .count()
    };
    let live = corpus_mpd("dash_dynamic");
    assert_eq!(of(&live), 0);
    // La même Period, close après 2 s, en a 6 dans sa timeline.
    let short = live.replace(
        r#"<Period id="0" start="PT0.0S">"#,
        r#"<Period id="0" start="PT0.0S" duration="PT2S">"#,
    );
    assert_ne!(short, live);
    assert!(of(&short) > 0);
}

/// `dash-representation-duration-mismatch` d'un direct jugé par sa fin : chemin, `ms`, `period_ms`.
fn ends(text: &str) -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    for f in checked(text) {
        if f.def.id == "dash-representation-duration-mismatch" {
            assert_eq!(txt(&f, "basis"), "end");
            let (Param::UInt(ms), Param::UInt(p)) = (param(&f, "ms"), param(&f, "period_ms"))
            else {
                panic!("{f:?}")
            };
            out.push((f.pos.path.0, ms, p));
        }
    }
    out
}

/// `text` où chaque `from` présent devient `to`.
fn swap(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "{from}");
    text.replace(from, to)
}

const PUBLISHED: &str = r#"publishTime="2026-01-01T00:00:20Z""#;

/// `dash_dynamic` (Period 0 de 16 s, publiée à 20 s) sans les segments vidéo de 12 à 16 s.
fn cut_live() -> String {
    let text = swap(
        &corpus_mpd("dash_dynamic"),
        r#"<S t="153600" d="25600" />"#,
        "",
    );
    swap(&text, r#"<S t="179200" d="25600" />"#, "")
}

/// Les trois Representations vidéo de [`cut_live`], finies à 12 s.
fn cut_found() -> Vec<(String, u64, u64)> {
    (0..3)
        .map(|r| {
            let path = format!("Period[0]/AdaptationSet[0]/Representation[{r}]");
            (path, 12_000, 16_000)
        })
        .collect()
}

/// `text`, sa Period 1 annoncée avec ses `AdaptationSet` mais sans aucun segment.
fn next_unstarted(text: &str) -> String {
    let (before, next) = text.split_at(text.find(r#"<Period id="1""#).unwrap());
    let kept: Vec<_> = next.lines().filter(|l| !l.contains("<S t=")).collect();
    assert!(kept.len() < next.lines().count());
    format!("{before}{}", kept.join("\n"))
}

/// Period close (finie à la publication, la suivante a des segments) dont la fin manque.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn closed_live_period_is_judged_by_its_end() {
    assert_eq!(ends(&cut_live()), cut_found());
}

/// Une fenêtre se raccourcit par le début : rien ne manque.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn closed_live_period_may_lose_its_start() {
    let live = corpus_mpd("dash_dynamic");
    let text = swap(&live, r#"<S t="128000" d="25600" />"#, "");
    assert_eq!(ends(&swap(&text, r#"<S t="153600" d="25600" />"#, "")), []);
}

/// Publiée à 14 s, avant la fin de la Period.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn live_period_published_before_its_end_is_open() {
    let open = r#"publishTime="2026-01-01T00:00:14Z""#;
    assert_eq!(ends(&swap(&cut_live(), PUBLISHED, open)), []);
}

/// Sans `@publishTime`, rien ne dit que la Period est finie, même si la suivante a des segments.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn live_period_without_publish_time_is_not_judged() {
    assert_eq!(ends(&swap(&cut_live(), PUBLISHED, "")), []);
}

/// Period suivante annoncée d'avance (coupure programmée), sans `@publishTime`.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn next_period_announced_without_publish_time() {
    assert_eq!(ends(&swap(&next_unstarted(&cut_live()), PUBLISHED, "")), []);
}

/// Fin de Period à peine passée, la suivante encore sans segment : packager en retard.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn next_period_without_segments_just_after_the_end() {
    let just = r#"publishTime="2026-01-01T00:00:16Z""#;
    assert_eq!(
        ends(&swap(&next_unstarted(&cut_live()), PUBLISHED, just)),
        []
    );
}

/// Sans `@availabilityStartTime`, la publication ne se compare pas à la fin de la Period.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn live_period_without_availability_start_is_not_judged() {
    let start = r#"availabilityStartTime="2026-01-01T00:00:00Z""#;
    assert_eq!(ends(&swap(&cut_live(), start, "")), []);
}

/// La Period suivante liste ses segments par une `SegmentTimeline` héritée de l'`AdaptationSet`.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn next_period_with_an_inherited_timeline_closes() {
    let set = r#"<Period id="1" start="PT16.0S">
		<AdaptationSet id="0" contentType="video" startWithSAP="1" segmentAlignment="true" bitstreamSwitching="true" frameRate="25/1" maxWidth="640" maxHeight="360" par="16:9">"#;
    let with = format!(
        r#"{set}<SegmentTemplate timescale="12800"><SegmentTimeline><S t="204800" d="25600"/></SegmentTimeline></SegmentTemplate>"#
    );
    // Les Representations n'ont plus de timeline à elles.
    let empty = "<SegmentTimeline>\n\t\t\t\t\t</SegmentTimeline>";
    let bare = swap(&next_unstarted(&cut_live()), empty, "");
    assert_eq!(ends(&swap(&bare, set, &with)), cut_found());
}

/// La Period suivante liste ses segments par une `SegmentList`.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn next_period_with_a_segment_list_closes() {
    let text = cut_live();
    let head = &text[..text.find(r#"<Period id="1""#).unwrap()];
    let next = r#"<Period id="1" start="PT16.0S"><AdaptationSet contentType="video" mimeType="video/mp4"><Representation id="n" bandwidth="1000"><SegmentList duration="2"><SegmentURL media="n-1.m4s"/></SegmentList></Representation></AdaptationSet></Period></MPD>"#;
    assert_eq!(ends(&format!("{head}{next}")), cut_found());
}
