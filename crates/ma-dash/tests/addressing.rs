//! Adressage des segments et chaîne des `BaseURL` (DASH.SEG.01, 02, 03, 05, 07, DASH.PARSE.05,
//! DASH.CHECK.02).

use std::collections::BTreeSet;
use std::fmt::Write as _;

use ma_core::Param;
use ma_trace::covers;

use ma_dash::{
    AddressingKind, ByteRange, Finding, MAX_FINDINGS_PER_MESSAGE, MAX_REP_ID_BYTES,
    MAX_SEGMENTS_PER_REPRESENTATION, MAX_TEMPLATE_IDENTIFIERS, MAX_URL_BYTES, Mpd, Nanos, RepRef,
    SegmentIter, Segmenter, Template, Url, base_url, base_url_findings, parse, resolve_base,
    segments,
};

fn mpd_at(text: &str, location: &str) -> (Mpd, Url) {
    let loc = Url::parse(location).unwrap();
    (parse(text.as_bytes(), &loc).unwrap().0, loc)
}

fn rep(set: u32, rep: u32) -> RepRef {
    RepRef {
        period: 0,
        set,
        rep,
    }
}

/// MPD d'une `Period` de `dur`, un `AdaptationSet` de contenu `set_body`, une `Representation`
/// d'attributs `rep_attrs` et de contenu `rep_body`.
fn one_rep(dur: &str, set_body: &str, rep_attrs: &str, rep_body: &str) -> String {
    format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="{dur}">
<Period id="p0" duration="{dur}"><AdaptationSet contentType="video">{set_body}
<Representation {rep_attrs} bandwidth="1000">{rep_body}</Representation>
</AdaptationSet></Period></MPD>"#
    )
}

fn seg_iter(text: &str) -> SegmentIter {
    let (mpd, loc) = mpd_at(text, "http://h/a/m.mpd");
    segments(&mpd, rep(0, 0), &loc).unwrap()
}

fn uris(it: &SegmentIter) -> Vec<String> {
    it.iter().map(|s| s.uri.to_string()).collect()
}

fn reason(f: &Finding) -> Option<String> {
    f.params.iter().find_map(|(n, v)| match (n, v) {
        (&"reason", Param::Text(t)) => Some(t.clone()),
        _ => None,
    })
}

/// URI de chaque Representation `0`/`1` du corpus, comparées aux fichiers du dossier.
fn corpus_matches(entry: &str) {
    let dir = ma_testkit::corpus_dir().join(entry);
    let text = std::fs::read_to_string(dir.join("manifest.mpd")).unwrap();
    let loc = Url::parse("http://h/c/manifest.mpd").unwrap();
    let (mpd, _) = parse(text.as_bytes(), &loc).unwrap();
    for (r, id) in [(0, "0"), (1, "1")] {
        let it = segments(&mpd, rep(0, r), &loc).unwrap();
        let got: BTreeSet<String> = it
            .iter()
            .map(|s| s.uri.path().trim_start_matches("/c/").to_owned())
            .collect();
        let want: BTreeSet<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with(&format!("seg-{id}-")))
            .collect();
        assert_eq!(got, want, "{entry} Representation {id}");
        assert_eq!(it.len(), want.len() as u64);
        let (init, _) = it.init().unwrap();
        assert_eq!(init.as_str(), format!("http://h/c/init-{id}.m4s"));
    }
}

#[covers("DASH.SEG.01")]
#[test]
fn template_number_corpus() {
    corpus_matches("dash_template_number");
    let dir = ma_testkit::corpus_dir().join("dash_template_number");
    let text = std::fs::read_to_string(dir.join("manifest.mpd")).unwrap();
    let (mpd, loc) = mpd_at(&text, "http://h/c/manifest.mpd");
    let it = segments(&mpd, rep(0, 0), &loc).unwrap();
    assert_eq!(it.kind(), AddressingKind::TemplateNumber);
    assert_eq!(it.get(1).unwrap().start, Nanos(2_000_000_000));
}

#[covers("DASH.SEG.01")]
#[test]
fn template_format_and_dollar() {
    let it = seg_iter(&one_rep(
        "PT5S",
        "",
        r#"id="0""#,
        r#"<SegmentTemplate timescale="10" duration="20" startNumber="7" media="seg_$Number%05d$_$$.m4s"/>"#,
    ));
    let u = uris(&it);
    assert_eq!(u.len(), 3);
    assert_eq!(u[0], "http://h/a/seg_00007_$.m4s");
    assert_eq!(u[2], "http://h/a/seg_00009_$.m4s");
    let last = it.get(2).unwrap();
    assert_eq!(last.start, Nanos(4_000_000_000));
    assert_eq!(last.duration, Nanos(1_000_000_000));
    assert_eq!(it.get(3), None);

    let (mpd, loc) = mpd_at(
        &one_rep(
            "PT5S",
            "",
            r#"id="0""#,
            r#"<SegmentTemplate timescale="10" duration="20" media="seg_$Foo$.m4s"/>"#,
        ),
        "http://h/a/m.mpd",
    );
    let err = segments(&mpd, rep(0, 0), &loc).unwrap_err();
    assert_eq!(err.def.id, "dash-template-invalid");
    assert_eq!(
        Template::parse("a$Number%0999d$").unwrap_err().def.id,
        "dash-template-invalid"
    );
    assert_eq!(
        Template::parse("$RepresentationID$_$Bandwidth$_$Time$_$Number%03d$")
            .unwrap()
            .expand("v", 4, 1000, 90)
            .as_deref(),
        Some("v_1000_90_004")
    );
}

#[covers("DASH.SEG.02")]
#[test]
fn timeline_corpus() {
    corpus_matches("dash_template_time");
    corpus_matches("dash_timeline_number");
}

fn timeline(dur: &str, extra: &str, s: &str) -> SegmentIter {
    seg_iter(&one_rep(
        dur,
        "",
        r#"id="0""#,
        &format!(
            r#"<SegmentTemplate timescale="90000" {extra} media="s_$Time$_$Number$.m4s"><SegmentTimeline>{s}</SegmentTimeline></SegmentTemplate>"#
        ),
    ))
}

#[covers("DASH.SEG.02")]
#[test]
fn timeline_repeat_open() {
    let it = timeline("PT60S", "", r#"<S t="0" d="540000" r="-1"/>"#);
    assert_eq!(it.kind(), AddressingKind::TemplateTimeline);
    assert_eq!(it.len(), 10);
    assert_eq!(it.get(9).unwrap().start, Nanos(54_000_000_000));
    assert_eq!(
        it.get(9).unwrap().uri.as_str(),
        "http://h/a/s_4860000_10.m4s"
    );
    // r = -1 jusqu'au t suivant.
    let it = timeline(
        "PT60S",
        "",
        r#"<S t="0" d="90000" r="-1"/><S t="270000" d="180000"/>"#,
    );
    assert_eq!(it.len(), 4);
}

#[covers("DASH.SEG.02")]
#[test]
fn timeline_pto() {
    let it = timeline(
        "PT60S",
        r#"presentationTimeOffset="900000""#,
        r#"<S t="900000" d="90000" r="2"/>"#,
    );
    let s = it.get(0).unwrap();
    assert_eq!(s.start, Nanos(0));
    assert_eq!(s.time, Some(900_000));
    assert_eq!(it.get(2).unwrap().start, Nanos(2_000_000_000));
}

#[covers("DASH.SEG.02")]
#[test]
fn timeline_1800() {
    let mut s = String::new();
    for i in 0..1800 {
        let _ = write!(s, r#"<S t="{}" d="180000"/>"#, i * 180_000);
    }
    let it = timeline("PT3600S", "", &s);
    assert_eq!(it.len(), 1800);
    let starts: Vec<u64> = it.iter().map(|s| s.time.unwrap()).collect();
    assert!(starts.windows(2).all(|w| w[1] == w[0] + 180_000));
    assert_eq!(it.get(1799).unwrap().number, Some(1800));
}

#[covers("DASH.SEG.03")]
#[test]
fn segment_list_order_and_range() {
    let dir = ma_testkit::corpus_dir().join("dash_list");
    let text = std::fs::read_to_string(dir.join("manifest.mpd")).unwrap();
    let (mpd, loc) = mpd_at(&text, "http://h/c/manifest.mpd");
    let it = segments(&mpd, rep(0, 0), &loc).unwrap();
    assert_eq!(it.kind(), AddressingKind::List);
    let u = uris(&it);
    let want: Vec<String> = (1..=6)
        .map(|i| format!("http://h/c/seg-0-{i}.m4s"))
        .collect();
    assert_eq!(u, want);
    assert_eq!(it.init().unwrap().0.as_str(), "http://h/c/init-0.m4s");

    let it = seg_iter(&one_rep(
        "PT4S",
        "",
        r#"id="0""#,
        r#"<SegmentList timescale="1" duration="2"><SegmentURL media="a.m4s" mediaRange="1000-1999"/><SegmentURL media="b.m4s"/></SegmentList>"#,
    ));
    let s = it.get(0).unwrap();
    assert_eq!(
        s.range,
        Some(ByteRange {
            start: 1000,
            end_incl: 1999
        })
    );
    assert_eq!(it.get(1).unwrap().start, Nanos(2_000_000_000));
}

#[covers("DASH.SEG.05")]
#[test]
fn inheritance_combines_levels() {
    let it = seg_iter(&one_rep(
        "PT6S",
        r#"<SegmentTemplate media="x_$RepresentationID$_$Number$.m4s" timescale="1000" duration="2000" initialization="i_$RepresentationID$.mp4"/>"#,
        r#"id="v1""#,
        r#"<SegmentTemplate startNumber="5"/>"#,
    ));
    assert_eq!(
        uris(&it),
        vec![
            "http://h/a/x_v1_5.m4s",
            "http://h/a/x_v1_6.m4s",
            "http://h/a/x_v1_7.m4s"
        ]
    );
    assert_eq!(it.init().unwrap().0.as_str(), "http://h/a/i_v1.mp4");

    // segment_info_conflict
    let (mpd, loc) = mpd_at(
        &one_rep(
            "PT6S",
            "",
            r#"id="0""#,
            r#"<SegmentBase indexRange="0-99"/><SegmentTemplate media="a$Number$" duration="1"/>"#,
        ),
        "http://h/a/m.mpd",
    );
    let err = segments(&mpd, rep(0, 0), &loc).unwrap_err();
    assert_eq!(err.def.id, "dash-segment-info-conflict");

    // SegmentBase seul : longueur 0.
    let it = seg_iter(&one_rep(
        "PT6S",
        "",
        r#"id="0""#,
        r#"<SegmentBase indexRange="0-99"/>"#,
    ));
    assert_eq!(it.kind(), AddressingKind::Base);
    assert_eq!(it.len(), 0);
    assert!(it.base().is_some());
}

#[covers("DASH.SEG.07")]
#[test]
fn count_capped() {
    ma_testkit::reset_vm_hwm();
    let before = ma_testkit::vm_hwm();
    let it = timeline("PT10S", "", r#"<S t="0" d="1" r="1000000000"/>"#);
    assert_eq!(it.len(), MAX_SEGMENTS_PER_REPRESENTATION);
    assert!(it.capped());
    assert!(
        it.findings()
            .iter()
            .any(|f| f.def.id == "dash-segment-count-capped")
    );
    assert_eq!(it.iter().count() as u64, MAX_SEGMENTS_PER_REPRESENTATION);
    assert!(it.get(MAX_SEGMENTS_PER_REPRESENTATION).is_none());
    let after = ma_testkit::vm_hwm();
    assert!(
        after.saturating_sub(before) < 16 << 20,
        "{before} -> {after}"
    );

    for attrs in [
        r#"duration="0" timescale="1""#,
        r#"duration="2" timescale="0""#,
    ] {
        let (mpd, loc) = mpd_at(
            &one_rep(
                "PT6S",
                "",
                r#"id="0""#,
                &format!(r#"<SegmentTemplate media="a$Number$" {attrs}/>"#),
            ),
            "http://h/a/m.mpd",
        );
        let err = segments(&mpd, rep(0, 0), &loc).unwrap_err();
        assert_eq!(err.def.id, "dash-malformed-attribute");
    }
}

#[covers("DASH.PARSE.05")]
#[test]
fn base_url_chain() {
    let text = one_rep(
        "PT2S",
        "<BaseURL>video/</BaseURL>",
        r#"id="0""#,
        r#"<BaseURL>v1/</BaseURL><SegmentTemplate media="seg_$Number$.m4s" duration="2" timescale="1"/>"#,
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let it = segments(&mpd, rep(0, 0), &loc).unwrap();
    assert_eq!(uris(&it), vec!["http://h/a/video/v1/seg_1.m4s"]);

    let text = one_rep(
        "PT2S",
        "<BaseURL>video/</BaseURL>",
        r#"id="0""#,
        r#"<BaseURL>http://cdn/x/</BaseURL><SegmentTemplate media="seg_$Number$.m4s" duration="2" timescale="1"/>"#,
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    assert_eq!(
        uris(&segments(&mpd, rep(0, 0), &loc).unwrap()),
        vec!["http://cdn/x/seg_1.m4s"]
    );

    // Requête de l'emplacement non transmise ; celle d'une BaseURL l'est.
    let plain = one_rep(
        "PT2S",
        "",
        r#"id="0""#,
        r#"<SegmentTemplate media="seg_$Number$.m4s" duration="2" timescale="1"/>"#,
    );
    let (mpd, loc) = mpd_at(&plain, "http://h/a/m.mpd?tok=x");
    assert_eq!(
        uris(&segments(&mpd, rep(0, 0), &loc).unwrap()),
        vec!["http://h/a/seg_1.m4s"]
    );
    let (u, _) = base_url(&mpd, rep(0, 0), &loc);
    assert_eq!(u.as_str(), "http://h/a/m.mpd?tok=x");

    let text = one_rep(
        "PT2S",
        "<BaseURL>one/</BaseURL><BaseURL>two/</BaseURL>",
        r#"id="0""#,
        "",
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let (u, f) = base_url(&mpd, rep(0, 0), &loc);
    assert_eq!(u.as_str(), "http://h/a/one/");
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].def.id, "dash-baseurl-alternate");
}

#[test]
fn epoch_scale_times_exact() {
    let it = seg_iter(&one_rep(
        "PT300S",
        "",
        r#"id="0""#,
        r#"<SegmentTemplate timescale="10000000" presentationTimeOffset="16999999000000000" media="t_$Time$.m4s"><SegmentTimeline><S t="17000000000000000" d="20000000" r="-1"/></SegmentTimeline></SegmentTemplate>"#,
    ));
    let s = it.get(0).unwrap();
    assert_eq!(s.uri.as_str(), "http://h/a/t_17000000000000000.m4s");
    assert_eq!(s.start, Nanos(100_000_000_000));
    assert_eq!(s.duration, Nanos(2_000_000_000));
    // de 100 s à 300 s : 100 segments de 2 s.
    assert_eq!(it.len(), 100);
    assert_eq!(
        it.get(99).unwrap().uri.as_str(),
        "http://h/a/t_17000001980000000.m4s"
    );
}

#[test]
fn template_query_and_special_id() {
    assert_eq!(
        Template::parse("seg_$RepresentationID$_$Number$.m4s?tok=a%2Fb")
            .unwrap()
            .expand("video 1", 1, 0, 0)
            .as_deref(),
        Some("seg_video%201_1.m4s?tok=a%2Fb")
    );
    let it = seg_iter(&one_rep(
        "PT2S",
        "",
        r#"id="v-1_x""#,
        r#"<SegmentTemplate media="seg_$RepresentationID$_$Number$.m4s?tok=a%2Fb" duration="2" timescale="1"/>"#,
    ));
    assert_eq!(uris(&it), vec!["http://h/a/seg_v-1_x_1.m4s?tok=a%2Fb"]);
}

#[covers("DASH.CHECK.02")]
#[test]
fn unsafe_representation_id_refused() {
    for id in ["..", ".", "a/b", "a b"] {
        let (mpd, loc) = mpd_at(
            &one_rep(
                "PT2S",
                "",
                &format!(r#"id="{id}""#),
                r#"<SegmentTemplate media="$RepresentationID$/s_$Number$.m4s" duration="2" timescale="1"/>"#,
            ),
            "http://h/a/m.mpd",
        );
        let err = segments(&mpd, rep(0, 0), &loc).unwrap_err();
        assert_eq!(err.def.id, "dash-malformed-attribute", "{id}");
        assert_eq!(reason(&err).as_deref(), Some("unsafe_id"), "{id}");
    }
    let it = seg_iter(&one_rep(
        "PT2S",
        "",
        r#"id="v-1_x""#,
        r#"<SegmentTemplate media="$RepresentationID$/s_$Number$.m4s" duration="2" timescale="1"/>"#,
    ));
    assert_eq!(uris(&it), vec!["http://h/a/v-1_x/s_1.m4s"]);
}

/// Valeurs extrêmes du MPD : ni panique, ni boucle, longueur bornée.
#[test]
fn hostile_values_bounded() {
    let max = u64::MAX;
    for (extra, s) in [
        (
            format!(r#"startNumber="{max}" presentationTimeOffset="{max}""#),
            format!(
                r#"<S t="{max}" d="{max}" r="-1"/><S d="1" r="{}"/>"#,
                i64::MAX
            ),
        ),
        (
            String::new(),
            r#"<S d="0" r="-1"/><S t="5" d="1" r="-7"/>"#.to_owned(),
        ),
        (
            String::new(),
            format!(r#"<S t="0" d="1" r="{}"/>"#, i64::MAX),
        ),
    ] {
        let it = timeline("P9999D", &extra, &s);
        assert!(it.len() <= MAX_SEGMENTS_PER_REPRESENTATION);
        let _ = it.iter().take(10).count();
        let _ = it.get(it.len().saturating_sub(1));
    }
    let it = seg_iter(&one_rep(
        "P9999D",
        "",
        r#"id="0""#,
        &format!(
            r#"<SegmentTemplate timescale="4294967295" duration="1" startNumber="{max}" media="$Number%032d$"/>"#
        ),
    ));
    assert!(it.capped());
    assert_eq!(it.get(1), None);
}

#[covers("DASH.SEG.05")]
#[test]
fn segment_base_inherited() {
    let it = seg_iter(&one_rep(
        "PT6S",
        r#"<SegmentBase timescale="90000" presentationTimeOffset="9"><Initialization sourceURL="init.mp4" range="0-99"/></SegmentBase>"#,
        r#"id="0""#,
        r#"<SegmentBase indexRange="100-199"/>"#,
    ));
    assert_eq!(it.kind(), AddressingKind::Base);
    let b = it.base().unwrap();
    assert_eq!(b.timescale, Some(90_000));
    assert_eq!(b.presentation_time_offset, Some(9));
    assert_eq!(
        b.index_range,
        Some(ByteRange {
            start: 100,
            end_incl: 199
        })
    );
    let (init, range) = it.init().unwrap();
    assert_eq!(init.as_str(), "http://h/a/init.mp4");
    assert_eq!(
        range,
        Some(ByteRange {
            start: 0,
            end_incl: 99
        })
    );
    // timescale nul hérité : refusé.
    let (mpd, loc) = mpd_at(
        &one_rep(
            "PT6S",
            r#"<SegmentBase timescale="0"/>"#,
            r#"id="0""#,
            r#"<SegmentBase indexRange="0-9"/>"#,
        ),
        "http://h/a/m.mpd",
    );
    assert_eq!(
        segments(&mpd, rep(0, 0), &loc).unwrap_err().def.id,
        "dash-malformed-attribute"
    );
}

#[test]
fn template_malformed_tags_and_missing_media() {
    for raw in [
        "$Number%d$",
        "seg_$Number%05d.m4s",
        "seg$",
        "$Number%0+5d$",
        "$Number%05x$",
    ] {
        assert_eq!(
            Template::parse(raw).unwrap_err().def.id,
            "dash-template-invalid",
            "{raw}"
        );
    }
    let (mpd, loc) = mpd_at(
        &one_rep(
            "PT6S",
            "",
            r#"id="0""#,
            r#"<SegmentTemplate duration="2" timescale="1"/>"#,
        ),
        "http://h/a/m.mpd",
    );
    let err = segments(&mpd, rep(0, 0), &loc).unwrap_err();
    assert_eq!(err.def.id, "dash-malformed-attribute");
    assert_eq!(reason(&err).as_deref(), Some("missing"));
}

#[test]
fn timeline_first_s_without_t_starts_at_zero() {
    let it = timeline(
        "PT60S",
        r#"presentationTimeOffset="90000""#,
        r#"<S d="90000" r="2"/>"#,
    );
    assert_eq!(it.get(0).unwrap().time, Some(0));
}

#[test]
fn unresolvable_base_url_reported() {
    let text = one_rep("PT2S", "<BaseURL>http://[bad/</BaseURL>", r#"id="0""#, "");
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let (u, f) = base_url(&mpd, rep(0, 0), &loc);
    assert_eq!(u.as_str(), "http://h/a/m.mpd");
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].def.id, "dash-malformed-attribute");
}

/// Développement borné (S21-2) : URL au plus [`MAX_URL_BYTES`], au plus
/// [`MAX_TEMPLATE_IDENTIFIERS`] identifiants par modèle, `@id` au plus [`MAX_REP_ID_BYTES`].
#[covers("DASH.SEG.01")]
#[test]
fn template_expansion_bounded() {
    // `@id` long (encodé trois fois plus long) répété dans le modèle : URL au-delà de la borne,
    // `dash-template-invalid` au lieu d'une URL.
    let id = "!".repeat(MAX_REP_ID_BYTES);
    let media = format!(
        "{}{}",
        "x".repeat(MAX_URL_BYTES / 2),
        "$RepresentationID$".repeat(MAX_TEMPLATE_IDENTIFIERS - 1)
    ) + "$Number$";
    let text = one_rep(
        "PT2S",
        "",
        &format!(r#"id="{id}""#),
        &format!(r#"<SegmentTemplate media="{media}" duration="2" timescale="1"/>"#),
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let e = segments(&mpd, rep(0, 0), &loc).unwrap_err();
    assert_eq!(e.def.id, "dash-template-invalid");
    // Même modèle à l'init : refusé aussi.
    let text = one_rep(
        "PT2S",
        "",
        &format!(r#"id="{id}""#),
        &format!(
            r#"<SegmentTemplate media="s$Number$" initialization="{media}" duration="2" timescale="1"/>"#
        ),
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    assert_eq!(
        segments(&mpd, rep(0, 0), &loc).unwrap_err().def.id,
        "dash-template-invalid"
    );
    let ok = Template::parse("$RepresentationID$").unwrap();
    assert!(ok.expand(&"a".repeat(MAX_URL_BYTES + 1), 1, 1, 1).is_none());
    assert_eq!(ok.expand("a", 1, 1, 1).as_deref(), Some("a"));
    // Trop d'identifiants.
    assert!(Template::parse(&"$Number$".repeat(MAX_TEMPLATE_IDENTIFIERS)).is_ok());
    assert!(Template::parse(&"$Number$".repeat(MAX_TEMPLATE_IDENTIFIERS + 1)).is_err());
    // `@id` trop long : inutilisable dans un chemin.
    let text = one_rep(
        "PT2S",
        "",
        &format!(r#"id="{}""#, "a".repeat(MAX_REP_ID_BYTES + 1)),
        r#"<SegmentTemplate media="$RepresentationID$-$Number$" duration="2" timescale="1"/>"#,
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let e = segments(&mpd, rep(0, 0), &loc).unwrap_err();
    assert_eq!(e.def.id, "dash-malformed-attribute");
    assert_eq!(reason(&e).as_deref(), Some("unsafe_id"));
}

/// Constats des `BaseURL` (S21-1) : une fois par élément porteur, jamais par Representation
/// qui en hérite ; bornés par message.
#[covers("DASH.PARSE.05")]
#[test]
fn base_url_findings_once_per_level_and_capped() {
    let reps: String = (0..2000).fold(String::new(), |mut acc, i| {
        let _ = write!(acc, r#"<Representation id="r{i}" bandwidth="1000"/>"#);
        acc
    });
    let text = format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2S">
<BaseURL>http://[bad/</BaseURL>
<Period id="p0" duration="PT2S"><AdaptationSet contentType="video"><BaseURL>one/</BaseURL><BaseURL>two/</BaseURL>
<SegmentTemplate media="$RepresentationID$-$Number$.m4s" duration="2" timescale="1"/>
{reps}
</AdaptationSet></Period></MPD>"#
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let f = base_url_findings(&mpd, &loc);
    let ids: Vec<_> = f.iter().map(|f| f.def.id).collect();
    assert_eq!(ids, ["dash-malformed-attribute", "dash-baseurl-alternate"]);
    // Le calcul des segments ne les répète pas.
    let it = segments(&mpd, rep(0, 1999), &loc).unwrap();
    assert!(it.findings().is_empty(), "{:?}", it.findings());
    assert_eq!(
        it.get(0).unwrap().uri.as_str(),
        "http://h/a/one/r1999-1.m4s"
    );

    // Une `BaseURL` de rechange dans chacune de 1 500 Representations : bornées.
    let reps: String = (0..1500).fold(String::new(), |mut acc, i| {
        let _ = write!(
            acc,
            r#"<Representation id="r{i}" bandwidth="1000"><BaseURL>a/</BaseURL><BaseURL>b/</BaseURL></Representation>"#
        );
        acc
    });
    let text = format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2S">
<Period id="p0" duration="PT2S"><AdaptationSet contentType="video">
<SegmentTemplate media="$Number$.m4s" duration="2" timescale="1"/>
{reps}
</AdaptationSet></Period></MPD>"#
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let f = base_url_findings(&mpd, &loc);
    let alt = f
        .iter()
        .filter(|f| f.def.id == "dash-baseurl-alternate")
        .count();
    assert_eq!(alt, MAX_FINDINGS_PER_MESSAGE);
    let capped: Vec<_> = f
        .iter()
        .filter(|f| f.def.id == "dash-findings-capped")
        .collect();
    assert_eq!(capped.len(), 1);
    assert!(
        capped[0]
            .params
            .iter()
            .any(|(n, v)| *n == "omitted" && *v == Param::UInt(500))
    );
}

/// URL trop longues (S22-2, S22-3) : `BaseURL` (avant et après la jonction), `SegmentURL@media`,
/// `Initialization@sourceURL` et modèle brut au-delà de [`MAX_URL_BYTES`] : refusés, jamais
/// développés ni joints.
#[covers("DASH.PARSE.05")]
#[test]
fn oversized_urls_refused() {
    let long = "a".repeat(MAX_URL_BYTES + 1);
    // `BaseURL` trop longue : sautée (base = emplacement), constat `too_long`.
    let text = one_rep(
        "PT2S",
        &format!("<BaseURL>{long}/</BaseURL>"),
        r#"id="0""#,
        r#"<SegmentTemplate media="s$Number$" duration="2" timescale="1"/>"#,
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    assert_eq!(resolve_base(&mpd, rep(0, 0), &loc), loc);
    let f = base_url_findings(&mpd, &loc);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].def.id, "dash-malformed-attribute");
    assert_eq!(reason(&f[0]).as_deref(), Some("too_long"));
    assert_eq!(
        seg_iter(&text).get(0).unwrap().uri.as_str(),
        "http://h/a/s1"
    );
    // Deux niveaux qui, joints, dépassent la borne : le second est sauté.
    let half = "b".repeat(MAX_URL_BYTES / 2 + 1);
    let text = format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2S">
<BaseURL>http://h/{half}/</BaseURL>
<Period id="p0" duration="PT2S"><AdaptationSet contentType="video"><BaseURL>{half}/</BaseURL>
<Representation id="0" bandwidth="1000"><SegmentTemplate media="s$Number$" duration="2" timescale="1"/></Representation>
</AdaptationSet></Period></MPD>"#
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    assert_eq!(
        resolve_base(&mpd, rep(0, 0), &loc).as_str(),
        format!("http://h/{half}/")
    );
    let f = base_url_findings(&mpd, &loc);
    assert_eq!(f.len(), 1);
    assert_eq!(reason(&f[0]).as_deref(), Some("too_long"));
    assert!(f[0].pos.path.0.contains("AdaptationSet"), "{:?}", f[0].pos);
    // `SegmentURL@media`, `Initialization@sourceURL` (liste ou `SegmentBase`) trop longs : un
    // constat `too_long`, jamais un silence (re-revue T6 n° 2, Minor 1).
    let too_long = |body: &str| {
        let (mpd, loc) = mpd_at(&one_rep("PT2S", "", r#"id="0""#, body), "http://h/a/m.mpd");
        let f = segments(&mpd, rep(0, 0), &loc).unwrap_err();
        assert_eq!(f.def.id, "dash-malformed-attribute");
        assert_eq!(reason(&f).as_deref(), Some("too_long"), "{body:.80}");
    };
    too_long(&format!(
        r#"<SegmentList duration="2" timescale="1"><Initialization sourceURL="{long}"/><SegmentURL media="s0"/></SegmentList>"#
    ));
    too_long(&format!(
        r#"<SegmentBase indexRange="0-9"><Initialization sourceURL="{long}"/></SegmentBase>"#
    ));
    // Base et développement qui ne tiennent ensemble que trop longs : `dash-template-invalid`.
    let base = "c".repeat(MAX_URL_BYTES - 100);
    let text = one_rep(
        "PT2S",
        &format!("<BaseURL>http://h/{base}/</BaseURL>"),
        r#"id="0""#,
        &format!(
            r#"<SegmentTemplate media="{}$Number$" duration="2" timescale="1"/>"#,
            "m".repeat(200)
        ),
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    assert_eq!(
        segments(&mpd, rep(0, 0), &loc).unwrap_err().def.id,
        "dash-template-invalid"
    );
    // Modèle absolu : la base ne compte pas.
    let text = one_rep(
        "PT2S",
        &format!("<BaseURL>http://h/{base}/</BaseURL>"),
        r#"id="0""#,
        r#"<SegmentTemplate media="http://cdn/s$Number$" duration="2" timescale="1"/>"#,
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let it = segments(&mpd, rep(0, 0), &loc).unwrap();
    assert_eq!(it.get(0).unwrap().uri.as_str(), "http://cdn/s1");
    // Modèle brut trop long : refusé avant toute analyse.
    assert!(Template::parse(&long).is_err());
    let text = one_rep(
        "PT2S",
        "",
        r#"id="0""#,
        &format!(r#"<SegmentTemplate media="{long}" duration="2" timescale="1"/>"#),
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    assert_eq!(
        segments(&mpd, rep(0, 0), &loc).unwrap_err().def.id,
        "dash-template-invalid"
    );
}

/// Déclarations partagées lues une fois (revue T6, hors périmètre 1) : 1 000 Representations
/// héritant d'un `SegmentTemplate` à timeline d'`AdaptationSet` ne font lire qu'un modèle de
/// média, un d'init et une timeline ; une `SegmentList` partagée, une liste.
#[covers("DASH.SEG.01")]
#[test]
fn shared_declarations_prepared_once() {
    let reps = |n: usize| {
        (0..n).fold(String::new(), |mut acc, i| {
            let _ = write!(acc, r#"<Representation id="r{i}" bandwidth="1000"/>"#);
            acc
        })
    };
    let s: String = (0..500).fold(String::new(), |mut acc, i| {
        let _ = write!(acc, r#"<S t="{}" d="2"/>"#, i * 2);
        acc
    });
    let text = format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT1000S">
<Period id="p0" duration="PT1000S"><AdaptationSet contentType="video">
<SegmentTemplate media="$RepresentationID$-$Time$.m4s" initialization="$RepresentationID$-init.m4s" timescale="1"><SegmentTimeline>{s}</SegmentTimeline></SegmentTemplate>
{}
</AdaptationSet></Period></MPD>"#,
        reps(1000)
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let mut sg = Segmenter::new(&mpd, &loc);
    for i in 0..1000 {
        let it = sg.segments(rep(0, i)).unwrap();
        assert_eq!(it.len(), 500);
    }
    let last = sg.segments(rep(0, 999)).unwrap();
    assert_eq!(last.get(1).unwrap().uri.as_str(), "http://h/a/r999-2.m4s");
    assert_eq!(last.init().unwrap().0.as_str(), "http://h/a/r999-init.m4s");
    let n = sg.prepared();
    assert_eq!(
        (n.templates, n.timelines, n.lists, n.retained_runs),
        (2, 1, 0, 500)
    );

    let urls: String = (0..100).fold(String::new(), |mut acc, i| {
        let _ = write!(acc, r#"<SegmentURL media="s{i}.m4s"/>"#);
        acc
    });
    let text = format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT200S">
<Period id="p0" duration="PT200S"><AdaptationSet contentType="video">
<SegmentList duration="2" timescale="1">{urls}</SegmentList>
{}
</AdaptationSet></Period></MPD>"#,
        reps(1000)
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let mut sg = Segmenter::new(&mpd, &loc);
    for i in 0..1000 {
        assert_eq!(sg.segments(rep(0, i)).unwrap().len(), 100);
    }
    let n = sg.prepared();
    assert_eq!((n.templates, n.timelines, n.lists), (0, 0, 1));
}

/// Timeline partagée, `presentationTimeOffset` redéfini par chaque Representation (S23) : la
/// timeline compacte n'est gardée qu'une fois, la partie ouverte (`r="-1"` final) se calcule par
/// Representation, contre sa Period et son décalage.
#[covers("DASH.SEG.01")]
#[test]
fn timeline_shared_across_pto_overrides() {
    let s: String = (0..2000).fold(String::new(), |mut acc, i| {
        let _ = write!(acc, r#"<S t="{}" d="2"/>"#, i * 2);
        acc
    });
    // Dernier `S` ouvert : jusqu'à la fin de la Period (10 000 s, décalée de `pto`).
    let reps = (0..500).fold(String::new(), |mut acc, i| {
        let _ = write!(
            acc,
            r#"<Representation id="r{i}" bandwidth="1000"><SegmentTemplate presentationTimeOffset="{}"/></Representation>"#,
            i * 2
        );
        acc
    });
    let text = format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT10000S">
<Period id="p0" duration="PT10000S"><AdaptationSet contentType="video">
<SegmentTemplate media="$RepresentationID$-$Time$.m4s" timescale="1"><SegmentTimeline>{s}<S t="4000" d="2" r="-1"/></SegmentTimeline></SegmentTemplate>
{reps}
</AdaptationSet></Period></MPD>"#
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let mut sg = Segmenter::new(&mpd, &loc);
    for i in 0..500u32 {
        let it = sg.segments(rep(0, i)).unwrap();
        // 2 000 segments fermés, puis (10 000 + pto − 4 000) / 2 ouverts.
        assert_eq!(it.len(), 2000 + 3000 + u64::from(i), "r{i}");
        let last = it.get(it.len() - 1).unwrap();
        assert_eq!(last.time, Some(10_000 + 2 * u64::from(i) - 2));
    }
    let n = sg.prepared();
    assert_eq!((n.timelines, n.retained_runs), (1, 2000));
}

/// Bases partagées (S24) : un niveau sans `BaseURL` propre reprend l'URL de son parent, sans
/// copie ; une seule URL gardée pour le MPD, puis une par Period ou `AdaptationSet` qui en
/// déclare une.
#[covers("DASH.SEG.05")]
#[test]
fn bases_shared_when_level_has_none() {
    let sets = |n: usize, own: bool| {
        (0..n).fold(String::new(), |mut acc, i| {
            let base = if own && i == 0 { "<BaseURL>a/</BaseURL>" } else { "" };
            let _ = write!(
                acc,
                r#"<AdaptationSet contentType="video">{base}<Representation id="r{i}" bandwidth="1000"/></AdaptationSet>"#
            );
            acc
        })
    };
    let text = format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT4S">
<BaseURL>http://cdn/x/</BaseURL>
<Period id="p0" duration="PT2S"><SegmentTemplate media="$RepresentationID$-$Number$.m4s" duration="2" timescale="1"/>{}</Period>
<Period id="p1" duration="PT2S"><BaseURL>p1/</BaseURL><SegmentTemplate media="$RepresentationID$-$Number$.m4s" duration="2" timescale="1"/>{}</Period></MPD>"#,
        sets(300, false),
        sets(2, true)
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let mut sg = Segmenter::new(&mpd, &loc);
    let first = |sg: &mut Segmenter<'_>, period: u32, set: u32| {
        let it = sg
            .segments(RepRef {
                period,
                set,
                rep: 0,
            })
            .unwrap();
        it.get(0).unwrap().uri.to_string()
    };
    for i in 0..300 {
        assert_eq!(first(&mut sg, 0, i), format!("http://cdn/x/r{i}-1.m4s"));
    }
    assert_eq!(first(&mut sg, 1, 0), "http://cdn/x/p1/a/r0-1.m4s");
    assert_eq!(first(&mut sg, 1, 1), "http://cdn/x/p1/r1-1.m4s");
    // MPD, Period p1, `AdaptationSet` 0 de p1.
    assert_eq!(sg.prepared().bases, 3);
}

/// MPD d'une Representation : `base` et `SegmentList` des `media`.
fn list_mpd(base: &str, medias: &[&str]) -> String {
    let mut urls = String::new();
    for m in medias {
        let _ = write!(urls, r#"<SegmentURL media="{m}"/>"#);
    }
    one_rep(
        "PT6S",
        &format!(
            r#"<BaseURL>{base}</BaseURL><SegmentList duration="2" timescale="1">{urls}</SegmentList>"#
        ),
        r#"id="v""#,
        "",
    )
}

/// `SegmentURL@media` dont la jonction échoue, ou trop longue (Ruling 17) : un constat situé sur
/// l'entrée, l'entrée marquée invalide à son rang, le reste de la liste calculable.
#[covers("DASH.SEG.03")]
#[test]
fn faulty_segment_url_keeps_the_rest() {
    let check = |base: &str, medias: &[&str], bad: &[(usize, &str)]| {
        let (mpd, loc) = mpd_at(&list_mpd(base, medias), "http://h/a/m.mpd");
        let it = segments(&mpd, rep(0, 0), &loc).unwrap();
        assert_eq!(it.len(), medias.len() as u64);
        let got: Vec<_> = it.iter().collect();
        assert_eq!(got.len(), medias.len(), "aucune entrée ne coupe la liste");
        for (i, s) in got.iter().enumerate() {
            assert_eq!(s.invalid, bad.iter().any(|(k, _)| *k == i), "entrée {i}");
            assert_eq!(s.rank as usize, i);
            if s.invalid {
                assert_eq!(s.uri.scheme(), "invalid");
                assert!(s.uri.as_str().len() < 600);
            }
        }
        let found: Vec<_> = it
            .findings()
            .iter()
            .map(|f| {
                assert_eq!(f.def.id, "dash-malformed-attribute");
                assert!(f.pos.line > 0);
                (f.pos.path.0.clone(), reason(f).unwrap())
            })
            .collect();
        let want: Vec<_> = bad
            .iter()
            .map(|(k, r)| {
                (
                    format!("Period[0]/AdaptationSet[0]/SegmentList[0]/SegmentURL[{k}]"),
                    (*r).to_owned(),
                )
            })
            .collect();
        assert_eq!(found, want);
    };
    let long = format!("http://h/{}/", "a".repeat(MAX_URL_BYTES - 16));
    let huge = "b".repeat(MAX_URL_BYTES + 1);
    check(
        "http://h/b/",
        &["s0", "http://[bad/", "s2"],
        &[(1, "syntax")],
    );
    check(
        "http://h/b/",
        &["http://[a/", "s1", &huge],
        &[(0, "syntax"), (2, "too_long")],
    );
    // Sous une base longue, seules les `media` relatives débordent.
    check(&long, &["/s0", "s1.m4s", "http://x/s2"], &[(1, "too_long")]);
}

/// Constats d'entrées fautives d'une liste héritée : une fois par entrée pour tout le calcul, et
/// au plus `MAX_FINDINGS_PER_MESSAGE` ; les suivants sont comptés.
#[covers("DASH.SEG.03")]
#[test]
fn faulty_segment_urls_bounded_and_shared() {
    let n = ma_dash::MAX_FINDINGS_PER_MESSAGE + 50;
    let urls = r#"<SegmentURL media="http://[bad/"/>"#.repeat(n);
    let mut reps = String::new();
    for i in 0..20 {
        let _ = write!(reps, r#"<Representation id="r{i}" bandwidth="1"/>"#);
    }
    let text = format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT4S"><Period><AdaptationSet mimeType="video/mp4"><SegmentList duration="2">{urls}</SegmentList>{reps}</AdaptationSet></Period></MPD>"#
    );
    let (mpd, loc) = mpd_at(&text, "http://h/a/m.mpd");
    let mut sg = Segmenter::new(&mpd, &loc);
    let found: usize = (0..20)
        .map(|i| {
            sg.segments(RepRef {
                period: 0,
                set: 0,
                rep: i,
            })
            .unwrap()
            .findings()
            .len()
        })
        .sum();
    assert_eq!(found, ma_dash::MAX_FINDINGS_PER_MESSAGE);
    assert_eq!(sg.omitted_urls(), 50);
}

/// `mediaRange` déclarée mais inutilisable (mal formée, inversée, longueur hors des entiers sur
/// 64 bits) : un constat, l'entrée invalide, jamais la ressource entière (Ruling 17).
#[covers("DASH.SEG.03")]
#[test]
fn faulty_media_range_is_an_invalid_entry() {
    for (range, why) in [
        ("abc", "syntax"),
        ("2000-1999", "range"),
        ("5-18446744073709551615", "overflow"),
        ("0-18446744073709551615", "overflow"),
        ("0-18446744073709551616", "syntax"),
    ] {
        let text = one_rep(
            "PT6S",
            &format!(
                r#"<SegmentList duration="2"><SegmentURL media="a" mediaRange="0-9"/><SegmentURL media="a" mediaRange="{range}"/><SegmentURL mediaRange="{range}"/></SegmentList>"#
            ),
            r#"id="v""#,
            "",
        );
        let (mpd, found) =
            ma_dash::parse(text.as_bytes(), &Url::parse("http://h/a/m.mpd").unwrap()).unwrap();
        let reasons: Vec<_> = found
            .iter()
            .filter(|f| f.def.id == "dash-malformed-attribute")
            .map(|f| {
                (
                    f.pos.path.0.rsplit('/').next().unwrap().to_owned(),
                    reason(f),
                )
            })
            .collect();
        assert_eq!(
            reasons,
            [
                ("SegmentURL@mediaRange".to_owned(), Some(why.to_owned())),
                ("SegmentURL@mediaRange".to_owned(), Some(why.to_owned()))
            ],
            "{range}"
        );
        let it = segments(&mpd, rep(0, 0), &Url::parse("http://h/a/m.mpd").unwrap()).unwrap();
        let got: Vec<_> = it.iter().collect();
        assert_eq!(
            got.iter().map(|s| s.invalid).collect::<Vec<_>>(),
            [false, true, true],
            "{range}"
        );
        assert!(got[1..].iter().all(|s| s.uri.scheme() == "invalid"));
    }
}

/// `Initialization` sous un `SegmentTemplate` : sa plage est gardée, la ressource entière n'est pas
/// l'init ; `@initialization` passe devant.
#[covers("DASH.SEG.01")]
#[test]
fn init_element_of_a_template() {
    let init = |attrs: &str, element: &str| {
        let body = format!(
            r#"<SegmentTemplate duration="2" media="s-$Number$.m4s" {attrs}>{element}</SegmentTemplate>"#
        );
        seg_iter(&one_rep("PT6S", &body, r#"id="v""#, "")).init()
    };
    let range = |start, end_incl| Some(ByteRange { start, end_incl });
    let at = |uri: &str, r| Some((Url::parse(uri).unwrap(), r));
    let of = r#"<Initialization sourceURL="i.mp4" range="0-99"/>"#;
    assert_eq!(init("", of), at("http://h/a/i.mp4", range(0, 99)));
    assert_eq!(
        init("", r#"<Initialization range="0-99"/>"#),
        at("http://h/a/m.mpd", range(0, 99))
    );
    assert_eq!(
        init("", r#"<Initialization sourceURL="i.mp4"/>"#),
        at("http://h/a/i.mp4", None)
    );
    assert_eq!(
        init(r#"initialization="i-$RepresentationID$.mp4""#, of),
        at("http://h/a/i-v.mp4", None)
    );
    assert_eq!(init("", "<Initialization/>"), None);
}

/// `Initialization@range` inutilisable : l'init reste déclaré, mais ne désigne rien.
#[covers("DASH.SEG.03", "DASH.SEG.04")]
#[test]
fn faulty_init_range_designates_nothing() {
    for body in [
        r#"<SegmentList duration="2"><Initialization sourceURL="i" range="9-1"/><SegmentURL media="a"/></SegmentList>"#,
        r#"<SegmentBase indexRange="5-9"><Initialization range="0-18446744073709551615"/></SegmentBase>"#,
        r#"<SegmentTemplate duration="2" media="$Number$"><Initialization sourceURL="i" range="9-1"/></SegmentTemplate>"#,
    ] {
        let it = seg_iter(&one_rep("PT6S", body, r#"id="v""#, ""));
        let (uri, range) = it.init().expect("init déclaré");
        assert_eq!((uri.scheme(), range), ("invalid", None), "{body}");
    }
}
