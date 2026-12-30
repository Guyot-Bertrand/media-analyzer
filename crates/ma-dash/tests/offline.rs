//! MPD d'une copie, réduit à ce qu'elle a (`offline_mpd`, `COPY.PLAY.01`). Aucun réseau.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use ma_dash::{
    DateTime, Mpd, Nanos, OfflineMpd, RepRef, SegmentIter, Segmenter, Url, live_segments,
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

/// D'un direct, ce qui n'est pas copié part aussi.
#[test]
#[covers("COPY.PLAY.01")]
fn a_live_is_reduced_too() {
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
