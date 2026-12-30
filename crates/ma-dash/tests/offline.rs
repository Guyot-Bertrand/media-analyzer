//! MPD d'une copie, réduit à ce qu'elle a et fini (`offline_mpd`, `COPY.PLAY.01`). Aucun réseau.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use ma_dash::{
    DateTime, Mpd, MpdType, Nanos, OfflineMpd, RepRef, SegmentIter, Segmenter, Url, live_segments,
    offline_mpd, parse_str, plain_mpd,
};
use ma_trace::covers;

const NS: &str = "xmlns=\"urn:mpeg:dash:schema:mpd:2011\"";
/// 1970-01-01 : l'heure du calcul se lit en secondes.
const AST: &str = "availabilityStartTime=\"1970-01-01T00:00:00Z\"";

fn base() -> Url {
    Url::parse("http://h.test/a/m.mpd").unwrap()
}

fn at(seconds: i128) -> DateTime {
    DateTime {
        unix_ns: seconds * 1_000_000_000,
    }
}

fn rep(period: u32, set: u32, rep: u32) -> RepRef {
    RepRef { period, set, rep }
}

fn model(text: &str) -> Mpd {
    parse_str(text, &base()).unwrap().0
}

/// `text` normalisé, puis réduit à `kept` à l'heure `now`.
fn offline(text: &str, kept: &[RepRef], now: i128) -> OfflineMpd {
    let text = plain_mpd(text, &mut || false).unwrap().unwrap();
    let kept: HashSet<RepRef> = kept.iter().copied().collect();
    offline_mpd(&text, &kept, at(now), &AtomicBool::new(false))
        .unwrap()
        .unwrap()
}

fn fixed(body: &str) -> String {
    format!("<MPD {NS} mediaPresentationDuration=\"PT12S\">{body}</MPD>")
}

fn live(attributes: &str, body: &str) -> String {
    format!(
        "<MPD {NS} type=\"dynamic\" {AST} minimumUpdatePeriod=\"PT2S\" {attributes}>{body}</MPD>"
    )
}

/// Representation `id` à modèle propre d'attributs `template`, au contenu `inside`.
fn own(id: &str, template: &str, inside: &str) -> String {
    format!(
        "<Representation id=\"{id}\" bandwidth=\"1\"><SegmentTemplate media=\"{id}-$Number$.m4s\" initialization=\"{id}.mp4\" {template}>{inside}</SegmentTemplate></Representation>"
    )
}

fn segments(m: &Mpd, at_: RepRef, now: i128) -> SegmentIter {
    let segs = Segmenter::new(m, &base()).segments(at_).unwrap();
    live_segments(m, at_, segs, at(now)).0
}

/// (URI, début en millisecondes) de chaque segment.
fn listed(segs: &SegmentIter) -> Vec<(String, u64)> {
    let one = |s: ma_dash::SegmentRef| {
        let name = s.uri.path().rsplit('/').next().unwrap_or_default();
        (name.to_owned(), s.start.0 / 1_000_000)
    };
    segs.iter().map(one).collect()
}

/// Les Representations non gardées partent, avec l'ensemble et la Period qui n'en ont plus ; les Period
/// gardées se suivent.
#[test]
#[covers("COPY.PLAY.01")]
fn what_the_copy_lacks_is_removed() {
    let text = fixed(&format!(
        "<Period id=\"p0\" duration=\"PT4S\"><AdaptationSet id=\"1\">{}</AdaptationSet></Period>\n\
         <Period id=\"p1\" duration=\"PT8S\"><AdaptationSet id=\"1\" maxWidth=\"1920\" lang=\"fr\">{}\n{}</AdaptationSet>\
         <AdaptationSet id=\"2\">{}</AdaptationSet></Period>",
        own("a", "duration=\"2\"", ""),
        own("b", "duration=\"2\"", ""),
        own("c", "duration=\"2\"", ""),
        own("d", "duration=\"2\"", ""),
    ));
    let out = offline(&text, &[rep(1, 0, 1)], 0);
    assert!(!out.live);
    let m = model(&out.text);
    assert_eq!(m.periods.len(), 1);
    let p = &m.periods[0];
    assert_eq!(p.id.as_deref(), Some("p1"));
    assert_eq!(p.resolved_start, Nanos(0));
    assert_eq!(p.resolved_duration, Some(Nanos(8_000_000_000)));
    assert_eq!(p.adaptation_sets.len(), 1);
    assert_eq!(p.adaptation_sets[0].representations.len(), 1);
    assert!(out.text.contains("lang=\"fr\"") && !out.text.contains("maxWidth"));
    assert!(out.text.contains("mediaPresentationDuration=\"PT8S\""));
    for gone in ["a-$", "b-$", "d-$", "p0"] {
        assert!(!out.text.contains(gone), "{gone} : {}", out.text);
    }
    let line = |t: &str| t.lines().position(|l| l.contains("id=\"c\"")).unwrap();
    assert_eq!(line(&out.text), line(&text));
    let was = segments(&model(&text), rep(1, 0, 1), 0);
    assert_eq!(listed(&segments(&m, rep(0, 0, 0), 0)), listed(&was));
}

/// Rien à retirer, ou rien de copié : le texte est rendu tel quel.
#[test]
#[covers("COPY.PLAY.01")]
fn a_whole_or_empty_copy_is_left_as_is() {
    let r = own("a", "duration=\"2\"", "");
    let text = fixed(&format!(
        "<Period><AdaptationSet>{r}</AdaptationSet></Period>"
    ));
    let plain = plain_mpd(&text, &mut || false).unwrap().unwrap();
    assert_eq!(offline(&text, &[rep(0, 0, 0)], 0).text, plain);
    assert_eq!(offline(&text, &[], 0).text, plain);
}

/// Aucune référence pendante vers ce qui est retiré ; ce qui cite un élément gardé reste.
#[test]
#[covers("COPY.PLAY.01")]
fn no_reference_to_what_is_removed_remains() {
    let r = |id: &str, more: &str| {
        format!(
            "<Representation id=\"{id}\" bandwidth=\"1\" {more}><SegmentTemplate media=\"{id}-$Number$\" duration=\"2\"/></Representation>"
        )
    };
    let property = |scheme: &str, value: &str| {
        format!("<SupplementalProperty schemeIdUri=\"{scheme}\" value=\"{value}\"/>")
    };
    let switching = "urn:mpeg:dash:adaptation-set-switching:2016";
    let text = fixed(&format!(
        "<Period><AdaptationSet id=\"1\">{}{}{}{}{}</AdaptationSet><AdaptationSet id=\"2\">{}</AdaptationSet><AdaptationSet id=\"3\">{}</AdaptationSet>\
         <Subset contains=\"1 2\"/><Subset contains=\"2\"/>\
         <Preselection id=\"x\" preselectionComponents=\"1 2\"/><Preselection id=\"y\" preselectionComponents=\"1 3\"/></Period>",
        property(switching, "2,3"),
        property("http://dashif.org/guidelines/trickmode", "2"),
        property("urn:mpeg:dash:preselection:2016", "tag,1 2"),
        r(
            "a",
            "dependencyId=\"gone b\" associationId=\"gone b\" associationType=\"cdsc vdep\""
        ),
        r("b", "associationId=\"gone\" associationType=\"cdsc\""),
        r("gone", ""),
        r("c", ""),
    ));
    let out = offline(&text, &[rep(0, 0, 0), rep(0, 0, 1), rep(0, 2, 0)], 0).text;
    assert!(!out.contains("gone"), "{out}");
    assert!(out.contains("dependencyId=\"b\"") && out.contains("associationId=\"b\""));
    assert!(out.contains("associationType=\"vdep\"") && !out.contains("cdsc"));
    assert!(out.contains(&property(switching, "3")));
    assert!(!out.contains("trickmode") && !out.contains("preselection:2016"));
    assert_eq!(out.matches("<Subset").count(), 1);
    assert!(out.contains("contains=\"1\""));
    assert!(!out.contains("id=\"x\"") && out.contains("id=\"y\""));
}

/// `ContentProtection` dont la source part avec son `AdaptationSet` : le premier élément gardé qui la
/// cite la reçoit entière, espaces de noms compris ; les suivants la citent encore.
#[test]
#[covers("COPY.PLAY.01")]
fn a_protection_keeps_its_source() {
    let set = |id: u32, inside: &str| {
        let r = own(&format!("r{id}"), "duration=\"2\"", "");
        format!("<AdaptationSet id=\"{id}\" {inside}{r}</AdaptationSet>\n")
    };
    let cites = |more: &str| format!("><ContentProtection schemeIdUri=\"urn:x\" ref=\"k\"{more}/>");
    let text = fixed(&format!(
        "<Period>{}{}{}{}</Period>",
        set(
            1,
            "xmlns:cenc=\"urn:mpeg:cenc:2013\"><ContentProtection schemeIdUri=\"urn:x\" refId=\"k\" cenc:default_KID=\"00000000-0000-0000-0000-000000000001\"><cenc:pssh>AAAA\nBBBB</cenc:pssh></ContentProtection>"
        ),
        set(2, &cites("")),
        set(3, &cites(" value=\"v\"")),
        set(
            4,
            "><ContentProtection schemeIdUri=\"urn:y\" ref=\"nowhere\"/>"
        ),
    ));
    let all = [rep(0, 0, 0), rep(0, 1, 0), rep(0, 2, 0), rep(0, 3, 0)];
    let out = offline(&text, &all[1..], 0).text;
    let m = model(&out);
    let first = &m.periods[0].adaptation_sets[0].content_protection[0];
    assert_eq!(first.default_kids.len(), 1, "{out}");
    assert_eq!(out.matches("AAAA BBBB").count(), 1, "{out}");
    assert_eq!(out.matches("refId=\"k\"").count(), 1, "{out}");
    assert_eq!(out.matches(" ref=\"k\"").count(), 1, "{out}");
    assert!(out.find("refId=\"k\"") < out.find(" ref=\"k\""));
    assert!(out.contains("ref=\"nowhere\""));
    let line = |t: &str| t.lines().position(|l| l.contains("id=\"3\"")).unwrap();
    assert_eq!(line(&out), line(&text));
    // Source gardée : rien ne bouge.
    let out = offline(&text, &all[..3], 0).text;
    assert_eq!(out.matches(" ref=\"k\"").count(), 2, "{out}");
    assert_eq!(out.matches("<cenc:pssh>").count(), 1);
}

/// Citation écrite sur plusieurs lignes, MPD à BOM : la source y passe, et aucune ligne ne se décale.
#[test]
#[covers("COPY.PLAY.01")]
fn a_moved_protection_keeps_the_lines() {
    let r = |id: &str| own(id, "duration=\"2\"", "");
    for (tag, end) in [
        (
            "<ContentProtection\n  schemeIdUri=\"urn:x\"\n  ref=\"k\"\n",
            "/>",
        ),
        (
            "<ContentProtection\n ref=\"k\"\n schemeIdUri=\"urn:x\"\n",
            ">\n</ContentProtection\n>",
        ),
    ] {
        let text = format!(
            "\u{feff}<?xml version=\"1.0\"?>\n{}",
            fixed(&format!(
                "\n <Period>\n  <AdaptationSet id=\"1\">\n   <ContentProtection\n schemeIdUri=\"urn:x\"\n refId=\"k\">\n<x:pssh xmlns:x=\"urn:c\">AA\nBB</x:pssh></ContentProtection>\n   {}\n  </AdaptationSet>\n  <AdaptationSet id=\"2\">\n   {tag}{end}\n   {}\n  </AdaptationSet>\n </Period>\n",
                r("a"),
                r("b")
            ))
        );
        // Texte à BOM donné tel quel, puis resérialisé d'abord.
        let direct = offline_mpd(
            &text,
            &HashSet::from([rep(0, 1, 0)]),
            at(0),
            &AtomicBool::new(false),
        );
        for out in [
            direct.unwrap().unwrap().text,
            offline(&text, &[rep(0, 1, 0)], 0).text,
        ] {
            assert!(
                out.contains("AA BB") && out.contains("refId=\"k\""),
                "{out}"
            );
            assert!(!out.contains(" ref="), "{out}");
            let line = |t: &str| t.lines().position(|l| l.contains("id=\"b\"")).unwrap();
            assert_eq!(line(&out), line(&text), "{out}");
            assert_eq!(model(&out).periods[0].adaptation_sets.len(), 1);
        }
    }
}

/// Espaces de noms démesurés, répétés par des milliers de citations : pas retenus, la citation reste.
#[test]
#[covers("COPY.PLAY.01")]
fn huge_namespaces_are_not_kept() {
    let huge = "u".repeat(1 << 20);
    let cites = "<ContentProtection schemeIdUri=\"urn:x\" ref=\"k\"/>";
    let near =
        format!("<ContentProtection xmlns:q=\"urn:q\" schemeIdUri=\"urn:x\" ref=\"k\"/>{cites}");
    let r = |id: &str| own(id, "duration=\"2\"", "");
    let text = fixed(&format!(
        "<Period xmlns:p=\"{huge}\"><AdaptationSet><ContentProtection schemeIdUri=\"urn:x\" refId=\"k\"><p:pssh/></ContentProtection>{}</AdaptationSet><AdaptationSet>{}{}</AdaptationSet></Period>",
        r("a"),
        near.repeat(5_000),
        r("b")
    ));
    let out = offline(&text, &[rep(0, 1, 0)], 0).text;
    assert_eq!(out.matches(cites).count(), 5_000);
    assert!(!out.contains("p:pssh"));
}

/// Source d'une autre Period, retirée : placée une fois. Préfixe qui désigne un autre espace de noms chez
/// qui cite : la citation reste telle quelle, jamais un contenu lu de travers.
#[test]
#[covers("COPY.PLAY.01")]
fn a_protection_crosses_periods_not_namespaces() {
    let period = |id: u32, scope: &str, inside: &str| {
        let r = own(&format!("r{id}"), "duration=\"2\"", "");
        format!(
            "<Period duration=\"PT4S\"><AdaptationSet {scope}>{inside}{r}</AdaptationSet></Period>"
        )
    };
    let source = "<ContentProtection schemeIdUri=\"urn:x\" refId=\"k\"><p:pssh>AAAA</p:pssh></ContentProtection>";
    let cites = "<ContentProtection schemeIdUri=\"urn:x\" ref=\"k\"/>";
    for (scope, moved) in [("", 1), ("xmlns:p=\"urn:a\"", 1), ("xmlns:p=\"urn:b\"", 0)] {
        let text = fixed(&format!(
            "{}{}{}",
            period(1, "xmlns:p=\"urn:a\"", source),
            period(2, scope, cites),
            period(3, scope, cites)
        ));
        let out = offline(&text, &[rep(1, 0, 0), rep(2, 0, 0)], 0).text;
        assert_eq!(out.matches("AAAA").count(), moved, "{out}");
        assert_eq!(out.matches(cites).count(), 2 - moved, "{out}");
        assert_eq!(model(&out).periods.len(), 2);
    }
}

/// Repli DVB : retiré quand l'ensemble qu'il désigne n'est pas copié, gardé sinon.
#[test]
#[covers("COPY.PLAY.01")]
fn a_fallback_set_not_copied_is_not_cited() {
    let scheme = "urn:dvb:dash:fallback_adaptation_set:2014";
    let set = |id: u32, inside: &str| {
        let r = own(&format!("r{id}"), "duration=\"2\"", "");
        format!("<AdaptationSet id=\"{id}\">{inside}{r}</AdaptationSet>")
    };
    let to = format!("<SupplementalProperty schemeIdUri=\"{scheme}\" value=\"2\"/>");
    let text = fixed(&format!(
        "<Period>{}{}{}</Period>",
        set(1, &to),
        set(2, ""),
        set(3, "")
    ));
    let out = offline(&text, &[rep(0, 0, 0), rep(0, 2, 0)], 0).text;
    assert!(!out.contains(scheme), "{out}");
    let out = offline(&text, &[rep(0, 0, 0), rep(0, 1, 0)], 0).text;
    assert!(out.contains(&to), "{out}");
}

/// Durée fixe : la fenêtre est écrite, numéros gardés, et la Period commence au premier segment copié.
#[test]
#[covers("COPY.PLAY.01")]
fn a_live_of_fixed_duration_is_ended() {
    let r = own(
        "a",
        "duration=\"200\" timescale=\"100\" startNumber=\"5\" availabilityTimeOffset=\"1\"",
        "",
    );
    let text = live(
        "timeShiftBufferDepth=\"PT10S\" suggestedPresentationDelay=\"PT4S\"",
        &format!(
            "<Location>http://h.test/new.mpd</Location><Period start=\"PT100S\"><EventStream schemeIdUri=\"u\" timescale=\"10\"/><AdaptationSet>{r}</AdaptationSet></Period>\
             <UTCTiming schemeIdUri=\"urn:mpeg:dash:utc:http-iso:2014\" value=\"http://h.test/t\"/>"
        ),
    );
    let was = segments(&model(&text), rep(0, 0, 0), 200);
    let was = listed(&was);
    assert!(was.len() > 3 && was[0].1 > 0, "{was:?}");
    let out = offline(&text, &[rep(0, 0, 0)], 200);
    assert!(!out.live, "{}", out.text);
    for gone in [
        "dynamic",
        "availability",
        "minimumUpdatePeriod",
        "timeShiftBufferDepth",
        "suggestedPresentationDelay",
        "Location",
        "UTCTiming",
    ] {
        assert!(!out.text.contains(gone), "{gone} : {}", out.text);
    }
    let m = model(&out.text);
    assert_eq!(m.kind, MpdType::Static);
    let first = was[0].1;
    let moved: Vec<_> = was.iter().map(|(u, t)| (u.clone(), t - first)).collect();
    // Bien plus tard : la fenêtre ne bouge plus.
    assert_eq!(listed(&segments(&m, rep(0, 0, 0), 9_000)), moved);
    let lasts = was.len() as u64 * 2_000_000_000;
    assert_eq!(m.periods[0].resolved_start, Nanos(0));
    assert_eq!(m.periods[0].resolved_duration, Some(Nanos(lasts)));
    // 1 dixième par 100 ms.
    let events = format!("presentationTimeOffset=\"{}\"", first / 100);
    assert!(out.text.contains(&events), "{}", out.text);
}

/// Timeline sans fin, et timeline close d'une autre échelle : mêmes segments, synchronisés.
#[test]
#[covers("COPY.PLAY.01")]
fn a_live_timeline_is_ended() {
    let open = own(
        "a",
        "timescale=\"10\"",
        "<SegmentTimeline><S t=\"0\" d=\"20\" r=\"3\"/><S d=\"40\" r=\"-1\"/></SegmentTimeline>",
    );
    let closed = own(
        "b",
        "timescale=\"1000\" startNumber=\"7\"",
        "<SegmentTimeline><S t=\"4000\" d=\"2000\" r=\"9\"/></SegmentTimeline>",
    );
    let text = live(
        "",
        &format!(
            "<Period start=\"PT0S\"><AdaptationSet>{open}</AdaptationSet><AdaptationSet>{closed}</AdaptationSet></Period>"
        ),
    );
    for kept in [&[rep(0, 0, 0), rep(0, 1, 0)][..], &[rep(0, 1, 0)]] {
        let out = offline(&text, kept, 24);
        assert!(!out.live, "{}", out.text);
        assert!(!out.text.contains("r=\"-1\""));
        let m = model(&out.text);
        let was = model(&text);
        let cut = if kept.len() == 2 { 0 } else { 4_000 };
        for (set, k) in (0u32..).zip(kept) {
            let old = listed(&segments(&was, *k, 24));
            let old: Vec<_> = old.into_iter().map(|(u, t)| (u, t - cut)).collect();
            assert!(old.len() > 3);
            assert_eq!(listed(&segments(&m, rep(0, set, 0), 24)), old);
        }
        assert_eq!(
            m.periods[0].resolved_duration,
            Some(Nanos(24_000_000_000 - cut * 1_000_000))
        );
    }
}

/// Adressé par `$Time$` ou par une liste : `FFmpeg` prend `@startNumber` pour un rang ; écrit 0.
#[test]
#[covers("COPY.PLAY.01")]
fn an_unused_start_number_is_zero() {
    let timed = |id: &str, inside: &str| {
        format!(
            "<Representation id=\"{id}\" bandwidth=\"1\"><SegmentTemplate media=\"{id}-$Time$.m4s\" startNumber=\"40\">{inside}</SegmentTemplate></Representation>"
        )
    };
    let text = live(
        "",
        &format!(
            "<Period start=\"PT0S\"><AdaptationSet>{}{}<Representation id=\"c\" bandwidth=\"1\"><SegmentList duration=\"2\" startNumber=\"40\"><SegmentURL media=\"1\"/><SegmentURL media=\"2\"/></SegmentList></Representation></AdaptationSet></Period>",
            timed(
                "a",
                "<SegmentTimeline><S t=\"0\" d=\"2\" r=\"3\"/></SegmentTimeline>"
            ),
            timed(
                "b",
                "<SegmentTimeline><S t=\"0\" d=\"2\" r=\"-1\"/></SegmentTimeline>"
            ),
        ),
    );
    let all = [rep(0, 0, 0), rep(0, 0, 1), rep(0, 0, 2)];
    let out = offline(&text, &all, 8);
    assert!(!out.live, "{}", out.text);
    assert_eq!(out.text.matches("startNumber=\"0\"").count(), 3);
    let (was, is) = (model(&text), model(&out.text));
    for r in all {
        assert_eq!(listed(&segments(&is, r, 8)), listed(&segments(&was, r, 8)));
    }
}

/// Une Representation sans segment dans la fenêtre part ; sans aucun segment, le MPD reste en direct.
#[test]
#[covers("COPY.PLAY.01")]
fn an_empty_window_is_not_written_as_ended() {
    let text = live(
        "",
        &format!(
            "<Period id=\"p\" start=\"PT0S\" duration=\"PT10S\"><AdaptationSet>{}</AdaptationSet></Period>\
             <Period id=\"later\" start=\"PT10S\"><AdaptationSet>{}</AdaptationSet></Period>",
            own("a", "duration=\"2\"", ""),
            own("b", "duration=\"2\"", ""),
        ),
    );
    let both = [rep(0, 0, 0), rep(1, 0, 0)];
    let out = offline(&text, &both, 8);
    assert!(!out.live && !out.text.contains("later"), "{}", out.text);
    assert_eq!(
        model(&out.text).periods[0].resolved_duration,
        Some(Nanos(8_000_000_000))
    );
    let none = offline(&text, &both, 0);
    assert!(none.live && none.text.contains("dynamic"));
}

/// Adresse d'un direct sans durée connue (`SegmentBase`) : aucune fin n'est inventée, mais ce qui n'est
/// pas copié part quand même.
#[test]
#[covers("COPY.PLAY.01")]
fn a_live_of_unknown_duration_stays_live_but_reduced() {
    let r = |id: &str| {
        format!(
            "<Representation id=\"{id}\" bandwidth=\"1\"><BaseURL>{id}.mp4</BaseURL><SegmentBase indexRange=\"0-9\"/></Representation>"
        )
    };
    let text = live(
        "",
        &format!(
            "<Period start=\"PT0S\"><AdaptationSet>{}{}</AdaptationSet></Period>",
            r("a"),
            r("b")
        ),
    );
    let out = offline(&text, &[rep(0, 0, 0)], 8);
    assert!(out.live && out.text.contains("dynamic"));
    assert!(out.text.contains("a.mp4") && !out.text.contains("b.mp4"));
}

/// Annulé : rien n'est rendu. Un MPD illisible est une erreur.
#[test]
#[covers("COPY.PLAY.01")]
fn reducing_is_cancellable_and_refuses_what_it_cannot_read() {
    let text = fixed("<Period/>");
    let kept = HashSet::from([rep(0, 0, 0)]);
    assert_eq!(
        offline_mpd(&text, &kept, at(0), &AtomicBool::new(true)),
        None
    );
    let bad = offline_mpd("<MPD", &kept, at(0), &AtomicBool::new(false));
    assert!(matches!(bad, Some(Err(_))));
}
