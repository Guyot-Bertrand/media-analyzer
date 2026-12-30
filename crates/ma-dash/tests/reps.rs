//! Place des Representations dans le texte d'un MPD (`mpd_reps`) et MPD resérialisé (`plain_mpd`),
//! pour la copie locale (`COPY.PLAY.01`). Aucun réseau.

use std::path::Path;

use ma_dash::{
    DashError, InfoPlace, Mpd, RepPlace, RepRef, Segmenter, Template, Url, mpd_reps, mpd_uris,
    parse_str, plain_mpd, uri_value,
};
use ma_trace::covers;

const HEAD: &str = "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" mediaPresentationDuration=\"PT8S\">";

fn base() -> Url {
    Url::parse("http://h.test/a/m.mpd").unwrap()
}

fn mpd(body: &str) -> String {
    format!("{HEAD}{body}</MPD>")
}

/// MPD d'un `AdaptationSet` de contenu `set`.
fn set(set: &str) -> String {
    mpd(&format!(
        "<Period><AdaptationSet>{set}</AdaptationSet></Period>"
    ))
}

fn places(text: &str) -> Vec<RepPlace> {
    mpd_reps(text, &mut || false).unwrap().unwrap()
}

fn plain(text: &str) -> String {
    plain_mpd(text, &mut || false).unwrap().unwrap()
}

fn refs(m: &Mpd) -> Vec<RepRef> {
    let mut out = Vec::new();
    for (period, p) in (0u32..).zip(&m.periods) {
        for (set, a) in (0u32..).zip(&p.adaptation_sets) {
            for (rep, _) in (0u32..).zip(&a.representations) {
                out.push(RepRef { period, set, rep });
            }
        }
    }
    out
}

/// MPD du corpus, des essais de lecture et des règles, et formes rares.
fn samples() -> Vec<(String, String)> {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut dirs = vec![
        here.join("tests/fixtures"),
        here.join("tests/fixtures/rules"),
    ];
    let corpus = here.join("../../corpus/generated");
    for e in std::fs::read_dir(corpus).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with("dash_") {
            dirs.push(e.path());
        }
    }
    let mut out = Vec::new();
    for d in dirs {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "mpd") {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                out.push((name, std::fs::read_to_string(&p).unwrap()));
            }
        }
    }
    assert!(out.len() > 5, "{}", out.len());
    let forms = [
        "<Representation id=\"a\"/><Representation id=\"b\" ></Representation>",
        "<SegmentTemplate media=\"$Number$\"/><Representation id=\"a\"/>",
        "<Representation id=\"a\"><Representation id=\"dedans\"/></Representation><Label><Representation/></Label>",
        "<x:Representation xmlns:x=\"urn:x\"/><Representation id=\"a\"/>",
        "<!-- <Representation/> --><Representation id=\"a\"><![CDATA[<Representation/>]]></Representation>",
    ];
    for f in forms {
        out.push((f.to_owned(), set(f)));
    }
    let prefixed = "<m:MPD xmlns:m=\"urn:mpeg:dash:schema:mpd:2011\"><m:Period><m:AdaptationSet><m:Representation id=\"a\"/><m:Representation id=\"b\"><m:BaseURL>b/</m:BaseURL></m:Representation></m:AdaptationSet></m:Period></m:MPD>";
    out.push(("préfixe".to_owned(), prefixed.to_owned()));
    out.push(("BOM".to_owned(), format!("\u{feff}{}", set(forms[0]))));
    out
}

#[covers("COPY.PLAY.01")]
#[test]
fn places_match_the_model() {
    for (name, text) in samples() {
        let (model, _) = parse_str(text.trim_start_matches('\u{feff}'), &base()).unwrap();
        for text in [text.clone(), plain(&text)] {
            let found = places(&text);
            let seen: Vec<RepRef> = found.iter().map(|p| p.rep).collect();
            assert_eq!(seen, refs(&model), "{name}");
            for p in &found {
                let tag = &text[p.open.clone()];
                assert!(
                    tag.starts_with(&format!("<{}Representation", p.prefix)) && tag.ends_with('>'),
                    "{name} : {tag}"
                );
                assert_eq!(p.self_closing, tag.ends_with("/>"), "{name}");
                // Mêmes déclarations que le modèle, à chaque niveau.
                let period = &model.periods[p.rep.period as usize];
                let set = &period.adaptation_sets[p.rep.set as usize];
                let rep = &set.representations[p.rep.rep as usize];
                let levels = [&period.segment_info, &set.segment_info, &rep.segment_info];
                for (i, d) in levels.into_iter().enumerate() {
                    assert_eq!(p.template[i].is_some(), d.template.is_some(), "{name}");
                    assert_eq!(p.list[i].is_some(), d.list.is_some(), "{name}");
                    assert_eq!(p.base_info[i].is_some(), d.base.is_some(), "{name}");
                    let urls = |i: &InfoPlace| i.urls.len();
                    assert_eq!(
                        p.list[i].as_ref().map(|l| urls(l)),
                        d.list.as_ref().map(|l| l.urls.len()),
                        "{name}"
                    );
                }
                assert_eq!(p.template_attrs.is_some(), p.template[2].is_some());
            }
        }
    }
}

/// Une insertion à chaque place donne un MPD où la Representation, et elle seule, la reçoit.
#[covers("COPY.PLAY.01")]
#[test]
fn insertions_reach_the_representation() {
    for (rep, want) in [
        ("<Representation id=\"a\"/>", "<Representation id=\"a\"|/>"),
        (
            "<Representation id=\"a\"></Representation>",
            "<Representation id=\"a\">|</Representation>",
        ),
        // Après les éléments communs, avant ce qui suit `BaseURL` dans le schéma.
        (
            "<Representation id=\"a\"><Label>x</Label> <SubRepresentation/><SegmentBase/></Representation>",
            "<Representation id=\"a\"><Label>x</Label> |<SubRepresentation/><SegmentBase/></Representation>",
        ),
        (
            "<Representation id=\"a\"><Label>x</Label>\n</Representation>",
            "<Representation id=\"a\"><Label>x</Label>|\n</Representation>",
        ),
        // Une `BaseURL` vide est lue avant les suivantes : la nôtre la précède.
        (
            "<Representation id=\"a\"><BaseURL/><SegmentBase/></Representation>",
            "<Representation id=\"a\">|<BaseURL/><SegmentBase/></Representation>",
        ),
    ] {
        let text = set(rep);
        let p = &places(&text)[0];
        assert_eq!(p.base, None);
        let shown = format!("{}|{}", &text[..p.insert], &text[p.insert..]);
        assert_eq!(shown, set(want));
    }
    let text = set(
        "<Representation id=\"a\"><BaseURL> x/ </BaseURL><BaseURL>y/</BaseURL><SegmentTemplate media=\"m\"/></Representation>",
    );
    let p = &places(&text)[0];
    assert_eq!(&text[p.base.clone().unwrap()], "x/");
    let at = p.template_attrs.unwrap();
    let text = format!("{} initialization=\"i\"{}", &text[..at], &text[at..]);
    let (m, _) = parse_str(&text, &base()).unwrap();
    let it = Segmenter::new(&m, &base()).segments(refs(&m)[0]).unwrap();
    assert_eq!(it.init().unwrap().0.as_str(), "http://h.test/a/x/i");
}

#[test]
fn reps_bounded_and_cancellable() {
    let text = set(&"<Representation/>".repeat(5_000));
    let mut asked = 0;
    let mut stop = || {
        asked += 1;
        asked > 2
    };
    assert!(mpd_reps(&text, &mut stop).is_none());
    assert!(plain_mpd(&text, &mut || true).is_none());
    for bad in [
        "<MPD",
        "<a/>",
        &text[..text.len() - 3],
        "<!DOCTYPE MPD><MPD/>",
    ] {
        assert!(mpd_reps(bad, &mut || false).unwrap().is_err(), "{bad}");
        // La racine n'est pas jugée par la resérialisation.
        let plain = plain_mpd(bad, &mut || false).unwrap();
        assert_eq!(plain.is_err(), bad != "<a/>", "{bad}");
    }
    // Balise qu'un autre lecteur lirait autrement : refusée.
    for bad in ["<a b=c/>", "<a b/>", "<a\"b/>", "<a 'b'=\"c\"/>"] {
        let r = plain_mpd(&mpd(bad), &mut || false).unwrap();
        assert!(matches!(r, Err(DashError::Xml { line: 1 })), "{bad} {r:?}");
    }
}

/// Lignes des éléments que le modèle lit.
fn lines(m: &Mpd) -> Vec<u32> {
    let mut out = vec![m.pos.line];
    let info = |d: &ma_dash::SegmentInfoDecl, out: &mut Vec<u32>| {
        if let Some(t) = &d.template {
            out.push(t.pos.line);
            out.extend(
                t.common
                    .timeline
                    .iter()
                    .flat_map(|t| &t.entries)
                    .map(|s| s.line),
            );
        }
        if let Some(l) = &d.list {
            out.push(l.pos.line);
            out.extend(l.urls.iter().map(|u| u.line));
        }
        out.extend(d.base.as_ref().map(|b| b.pos.line));
    };
    out.extend(m.base_urls.iter().map(|b| b.pos.line));
    for p in &m.periods {
        out.push(p.pos.line);
        out.extend(p.base_urls.iter().map(|b| b.pos.line));
        info(&p.segment_info, &mut out);
        for a in &p.adaptation_sets {
            out.push(a.pos.line);
            out.extend(a.content_protection.iter().map(|c| c.pos.line));
            out.extend(a.base_urls.iter().map(|b| b.pos.line));
            info(&a.segment_info, &mut out);
            for r in &a.representations {
                out.push(r.pos.line);
                out.extend(r.base_urls.iter().map(|b| b.pos.line));
                info(&r.segment_info, &mut out);
            }
        }
    }
    out
}

/// MPD resérialisé : mêmes segments, mêmes instants, mêmes lignes ; un second passage ne change rien.
#[covers("COPY.PLAY.01")]
#[test]
fn plain_mpd_keeps_the_model() {
    let odd = "<?xml version='1.0'\n encoding='utf-8' standalone=\"yes\"?>\n<!-- a\nb -->\n<MPD xmlns='urn:mpeg:dash:schema:mpd:2011'\n\ttype='static'  mediaPresentationDuration=\"PT\n8S\" mediaPresentationDuration='PT8S'>\n<?pi x\ny?>\n<Period><BaseURL>\n <!-- c\n--><![CDATA[p&q]]>&#47;\n</BaseURL>\n<AdaptationSet><SegmentTemplate media='s&quot;$Number$&amp;x&#10;y'\n duration=\"2\"\n/>\n<Representation id=\"a>b\"/>\n</AdaptationSet></Period>\n</MPD\n>\n<!-- fin -->\n";
    let mut all = samples();
    all.push(("décor".to_owned(), odd.to_owned()));
    for (name, text) in all {
        let out = plain(&text);
        assert_eq!(plain(&out), out, "{name}");
        assert_eq!(out.matches('\n').count(), text.matches('\n').count());
        let read = |t: &str| {
            parse_str(t.trim_start_matches('\u{feff}'), &base())
                .unwrap()
                .0
        };
        let (old, new) = (read(&text), read(&out));
        assert_eq!(lines(&new), lines(&old), "{name}\n{out}");
        let at = base();
        let (mut a, mut b) = (Segmenter::new(&old, &at), Segmenter::new(&new, &at));
        for r in refs(&old) {
            match (a.segments(r), b.segments(r)) {
                (Ok(x), Ok(y)) => {
                    assert_eq!(x.init(), y.init(), "{name}");
                    assert!(x.iter().eq(y.iter()), "{name}\n{out}");
                }
                (x, y) => assert_eq!(x.is_err(), y.is_err(), "{name}"),
            }
        }
    }
}

/// Un saut de ligne autour du « = » d'un attribut, gardé ou retiré, ne décale pas les éléments suivants.
#[covers("COPY.PLAY.01")]
#[test]
fn line_breaks_around_an_equals_sign_are_kept() {
    let text = mpd(
        "<Period duration=\n\"PT8S\" xml:base\n=\n'x' duration\n=\"PT9S\"><AdaptationSet id \n = \"1\"/>\n</Period>",
    );
    let out = plain(&text);
    let read = |t: &str| lines(&parse_str(t, &base()).unwrap().0);
    assert_eq!(read(&out), read(&text), "{out}");
    assert_eq!(
        out.matches('\n').count(),
        text.matches('\n').count(),
        "{out}"
    );
}

/// Rien de ce que deux lecteurs liraient autrement ne reste.
#[covers("COPY.PLAY.01")]
#[test]
fn plain_mpd_leaves_no_ornament() {
    let text = mpd(concat!(
        "<!--c--><?p i?><x:BaseURL xmlns:x=\"urn:x\">../x\n<y/></x:BaseURL><baseurl>z</baseurl>",
        "<BaseURL xml:base=\"file:///e\" a=\"1\" a=\"2\"> \u{2028}h<!--c-->t<![CDATA[&]]>\n</BaseURL>",
        "<Period q:schemaLocation=\"u ../../x.xsd\" b='\"&lt;\u{1}&inconnue;' c='\"&lt;\u{1}'><Label>&inconnue;</Label>",
        "<EventStream><Event><BaseURL>gardé</BaseURL></Event></EventStream></Period>",
    ));
    let head = format!("{HEAD}\n");
    assert_eq!(
        plain(&text),
        format!(
            "{head}<BaseURL a=\"1\">ht&amp;</BaseURL>\n<Period c=\"&quot;&lt;\u{fffd}\"><Label>&amp;inconnue;</Label><EventStream><Event><BaseURL>gardé</BaseURL></Event></EventStream></Period></MPD>"
        )
    );
}

/// Un modèle pour une Representation : ses segments, et rien d'elle dans les variables.
#[covers("COPY.PLAY.01")]
#[test]
fn template_of_one_representation() {
    for (raw, want) in [
        (
            "$RepresentationID$/$Number%05d$.m4s",
            "a%23%24b/$Number%05d$.m4s",
        ),
        ("$Bandwidth%04d$-$Time$$$x", "0007-$Time$$$x"),
        ("$$Number$$", "$$Number$$"),
    ] {
        let t = Template::parse(raw).unwrap();
        let one = t.of_representation("a#$b", 7).unwrap();
        assert_eq!(one, want);
        let one = Template::parse(&one).unwrap();
        assert_eq!(one.expand("z", 3, 9, 4), t.expand("a#$b", 3, 7, 4));
        assert!(!one.varies_by_representation());
    }
    let t = Template::parse("$Number$-$Time$").unwrap();
    assert!(t.uses_number() && t.uses_time());
    let long = "$RepresentationID$".repeat(16);
    let id = "x".repeat(ma_dash::MAX_URL_BYTES / 10);
    let t = Template::parse(&long).unwrap();
    assert_eq!(t.of_representation(&id, 0), None);
}

/// Les places d'URI du texte resérialisé ne portent ni blanc de bord ni saut de ligne.
#[test]
fn plain_uris_are_bare() {
    for (name, text) in samples() {
        let out = plain(&text);
        for u in mpd_uris(&out).unwrap() {
            let raw = &out[u.range.clone()];
            assert!(!raw.contains(['\n', '<']), "{name}");
            assert!(uri_value(raw, u.attr.is_some()).is_some(), "{name}");
            if u.attr.is_none() {
                assert!(out[..u.range.start].ends_with('>') && out[u.range.end..].starts_with('<'));
            }
        }
    }
}

/// Chaque `BaseURL` dit les Representations sous son niveau, par leur rang dans le document.
#[test]
fn base_urls_know_the_representations_under_them() {
    let two = "<BaseURL>a/</BaseURL><BaseURL>b/</BaseURL>";
    let rep = format!("<Representation>{two}</Representation>");
    let set = format!("<AdaptationSet>{two}{rep}{rep}</AdaptationSet>");
    let text = format!(
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">{two}<Period>{two}</Period><Period>{two}{set}{set}</Period></MPD>"
    );
    let under: Vec<_> = ma_dash::mpd_uris(&text)
        .unwrap()
        .into_iter()
        .filter(|u| u.alternate)
        .map(|u| u.under)
        .collect();
    let want = [0..4, 0..0, 0..4, 0..2, 0..1, 1..2, 2..4, 2..3, 3..4];
    assert_eq!(under, want);
    assert_eq!(mpd_reps(&text, &mut || false).unwrap().unwrap().len(), 4);
}
