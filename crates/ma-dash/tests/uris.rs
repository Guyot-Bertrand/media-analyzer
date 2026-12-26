//! URI d'un MPD et leur place dans le texte (`mpd_uris`, `NET.DL.03`) : ce que la copie locale
//! réécrit et contrôle. Aucun réseau.

use ma_dash::{
    DashError, MAX_MPD_URIS, MAX_URI_SCOPE_BYTES, MAX_URIS_PER_ELEMENT, MpdUri, RepRef, Segmenter,
    Template, Url, mpd_uris, mpd_uris_cancellable, parse, uri_value,
};
use ma_trace::covers;

const HEAD: &str = "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:dashif=\"https://dashif.org/CPS\" xmlns:ms=\"urn:microsoft\">";

/// `body` dans un MPD, puis ses URI.
fn mpd(body: &str) -> String {
    format!("{HEAD}{body}</MPD>")
}

/// Representation unique autour de `body`.
fn rep(body: &str) -> String {
    mpd(&format!(
        "<Period><AdaptationSet><Representation id=\"r\" bandwidth=\"5\">{body}</Representation></AdaptationSet></Period>"
    ))
}

/// (élément, attribut, distante, texte tel qu'écrit) de chaque URI.
fn seen<'t>(
    text: &'t str,
    uris: &[MpdUri],
) -> Vec<(&'static str, Option<&'static str>, bool, &'t str)> {
    uris.iter()
        .map(|u| (u.element, u.attr, u.remote, &text[u.range.clone()]))
        .collect()
}

/// Textes d'une chaîne de `BaseURL`.
fn chain<'t>(text: &'t str, u: &MpdUri) -> Vec<&'t str> {
    u.base_chain.iter().map(|r| &text[r.clone()]).collect()
}

fn scope(u: &MpdUri) -> Vec<(&str, Option<u64>)> {
    u.rep_scope.iter().map(|(i, b)| (i.as_str(), *b)).collect()
}

/// Chaque élément et attribut de la liste, à sa place exacte : copié ou distant.
#[covers("NET.DL.03")]
#[test]
fn uris_copied_and_remote() {
    let text = mpd(concat!(
        "\n<BaseURL> http://h/a/ </BaseURL>",
        "<Location>loc.mpd</Location><PatchLocation ttl=\"5\">patch.mpp</PatchLocation>",
        "<ContentSteering proxyServerURL=\"x\">steer.json</ContentSteering>",
        "<Metrics metrics=\"m\"><Reporting schemeIdUri=\"s\" value=\"https://h/rep\" dvb:reportingUrl=\"r/url\"/>",
        "<Reporting schemeIdUri=\"s\" value=\"1\"/></Metrics>",
        "<UTCTiming schemeIdUri=\"urn:mpeg:dash:utc:http-xsdate:2014\" value=\"http://t/1  t2\"/>",
        "<UTCTiming schemeIdUri=\"urn:mpeg:dash:utc:direct:2014\" value=\"2026-01-01T00:00:00Z\"/>",
        "<UTCTiming schemeIdUri=\"urn:mpeg:dash:utc:ntp:2014\" value=\"pool.ntp.test file:///etc/passwd\"/>",
        "<InitializationSet id=\"1\" initialization=\"iset.mp4\"/>",
        "<Period xlink:href='p&amp;.xml' xlink:actuate=\"onLoad\">",
        "<AdaptationSet><ContentProtection schemeIdUri=\"urn:x\"><dashif:Laurl>lic?a=1</dashif:Laurl>",
        "<ms:laurl licenseUrl=\"http://l/2\"/></ContentProtection>",
        "<Representation id=\"r\" bandwidth=\"5\">",
        "<SegmentTemplate media=\"m-é-$Number$\" initialization=\"i\" index=\"x\" bitstreamSwitching=\"b\">",
        "<RepresentationIndex sourceURL=\"tri\"/></SegmentTemplate>",
        "</Representation><Representation id=\"l\" bandwidth=\"5\">",
        "<SegmentList><Initialization sourceURL=\"li\"/><RepresentationIndex sourceURL=\"lri\"/>",
        "<BitstreamSwitching sourceURL=\"lbs\"/><SegmentURL media=\"s1\" index=\"s1x\" mediaRange=\"0-1\"/></SegmentList>",
        "</Representation></AdaptationSet></Period>",
    ));
    let uris = mpd_uris(&text).unwrap();
    let copied = false;
    let remote = true;
    assert_eq!(
        seen(&text, &uris),
        [
            ("BaseURL", None, copied, "http://h/a/"),
            ("Location", None, remote, "loc.mpd"),
            ("PatchLocation", None, remote, "patch.mpp"),
            ("attribute", Some("url"), remote, "x"),
            ("ContentSteering", None, remote, "steer.json"),
            ("Reporting", Some("value"), remote, "https://h/rep"),
            ("attribute", Some("url"), remote, "r/url"),
            ("UTCTiming", Some("value"), remote, "http://t/1"),
            ("UTCTiming", Some("value"), remote, "t2"),
            (
                "UTCTiming",
                Some("value"),
                remote,
                "pool.ntp.test file:///etc/passwd"
            ),
            (
                "InitializationSet",
                Some("initialization"),
                copied,
                "iset.mp4"
            ),
            ("xlink", Some("href"), remote, "p&amp;.xml"),
            ("Laurl", None, remote, "lic?a=1"),
            ("attribute", Some("url"), remote, "http://l/2"),
            ("SegmentTemplate", Some("media"), copied, "m-é-$Number$"),
            ("SegmentTemplate", Some("initialization"), copied, "i"),
            ("SegmentTemplate", Some("index"), copied, "x"),
            ("SegmentTemplate", Some("bitstreamSwitching"), copied, "b"),
            ("RepresentationIndex", Some("sourceURL"), copied, "tri"),
            ("Initialization", Some("sourceURL"), copied, "li"),
            ("RepresentationIndex", Some("sourceURL"), copied, "lri"),
            ("BitstreamSwitching", Some("sourceURL"), copied, "lbs"),
            ("SegmentURL", Some("media"), copied, "s1"),
            ("SegmentURL", Some("index"), copied, "s1x"),
        ]
    );
    // Modèles : `SegmentTemplate` et ses enfants seulement.
    let templates: Vec<&str> = uris
        .iter()
        .filter(|u| u.template)
        .map(|u| &text[u.range.clone()])
        .collect();
    assert_eq!(templates, ["m-é-$Number$", "i", "x", "b", "tri"]);
    // Chaque URI commence après le `<` de son élément.
    assert!(
        uris.iter()
            .all(|u| text[u.tag..].starts_with('<') && u.tag < u.range.start)
    );
    // Valeurs décodées comme par le lecteur.
    assert_eq!(uri_value("p&amp;.xml", true).as_deref(), Some("p&.xml"));
    assert_eq!(uri_value("a\nb&#x2e;", true).as_deref(), Some("a b."));
    assert_eq!(
        uri_value("http://h/<!-- c --><![CDATA[a&b]]>&amp;c", false).as_deref(),
        Some("http://h/a&b&c")
    );
    for (raw, attribute) in [("&x;", true), ("a&x;", false), ("<![CDATA[&]]>&x;", false)] {
        assert_eq!(uri_value(raw, attribute), None, "{raw}");
    }
}

/// Chaîne des `BaseURL` d'un modèle hérité et Representations qui en héritent, y compris quand
/// chacune a sa propre `BaseURL` : une entrée par chaîne, à la même place.
#[covers("NET.DL.03")]
#[test]
fn base_chain_and_scope() {
    let text = mpd(concat!(
        "<BaseURL>m/</BaseURL><BaseURL>secours/</BaseURL>",
        "<Period><SegmentTemplate initialization=\"pi\"/>",
        "<AdaptationSet><SegmentTemplate media=\"am\"/>",
        "<Representation id=\"a\" bandwidth=\"1\"/>",
        "<Representation bandwidth=\"2\"><SegmentTemplate index=\"rx\"/></Representation>",
        "<Representation id=\"c\"><BaseURL>c/</BaseURL></Representation>",
        "<BaseURL>s/</BaseURL></AdaptationSet>",
        "<AdaptationSet><Representation id=\"d\" bandwidth=\"4\"/></AdaptationSet>",
        "<AdaptationSet><SegmentTemplate media=\"vide\"/></AdaptationSet>",
        "<BaseURL>p/</BaseURL></Period>",
    ));
    let uris = mpd_uris(&text).unwrap();
    let of = |v: &str| -> Vec<&MpdUri> {
        uris.iter()
            .filter(|u| &text[u.range.clone()] == v)
            .collect()
    };
    // Modèle de l'AdaptationSet : `BaseURL` écrites après lui comprises ; `@id` absent = rang.
    let am = of("am");
    assert_eq!(am.len(), 2);
    assert_eq!(am[0].range, am[1].range);
    assert_eq!(chain(&text, am[0]), ["m/", "p/", "s/"]);
    assert_eq!(scope(am[0]), [("a", Some(1)), ("1", Some(2))]);
    assert_eq!(chain(&text, am[1]), ["m/", "p/", "s/", "c/"]);
    assert_eq!(scope(am[1]), [("c", None)]);
    // Modèle de la Period : toutes ses Representations, une entrée par chaîne.
    let mut pi: Vec<_> = of("pi")
        .iter()
        .map(|u| (chain(&text, u).join(""), scope(u)))
        .collect();
    pi.sort();
    assert_eq!(
        pi,
        [
            ("m/p/".to_owned(), vec![("d", Some(4))]),
            ("m/p/s/".to_owned(), vec![("a", Some(1)), ("1", Some(2))]),
            ("m/p/s/c/".to_owned(), vec![("c", None)]),
        ]
    );
    assert_eq!(scope(of("rx")[0]), [("1", Some(2))]);
    // Sans Representation : la chaîne du niveau, personne n'en hérite.
    assert_eq!(chain(&text, of("vide")[0]), ["m/", "p/"]);
    assert_eq!(of("vide")[0].rep_scope, Vec::new());
    // `BaseURL` : la chaîne de ses parents ; la seconde du niveau est de rechange.
    assert_eq!(chain(&text, of("c/")[0]), ["m/", "p/", "s/"]);
    assert_eq!(chain(&text, of("p/")[0]), ["m/"]);
    assert!(!of("m/")[0].alternate);
    assert!(of("secours/")[0].alternate);
    assert_eq!(of("secours/")[0].base_chain, Vec::new());
}

/// Un MPD d'une ligne a les mêmes URI que sa version indentée ; seules les plages bougent.
#[covers("NET.DL.03")]
#[test]
fn one_line_mpd_spans() {
    let indented =
        std::fs::read_to_string(ma_testkit::corpus_dir().join("dash_template_number/manifest.mpd"))
            .unwrap();
    let one: String = indented.lines().flat_map(|l| [l.trim(), " "]).collect();
    assert_eq!(one.lines().count(), 1);
    let (a, b) = (mpd_uris(&indented).unwrap(), mpd_uris(&one).unwrap());
    assert_eq!(a.len(), 6);
    assert_eq!(seen(&indented, &a), seen(&one, &b));
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(x.rep_scope, y.rep_scope);
        assert!(x.range.start > y.range.start, "plage décalée");
    }
}

/// 65 attributs URI sur un élément : rendus tous ; l'appelant applique sa borne par élément.
#[covers("NET.DL.03")]
#[test]
fn uris_per_element_counted() {
    let n = MAX_URIS_PER_ELEMENT + 1;
    let text = rep(&format!(
        "<SegmentList><SegmentURL {}/><SegmentURL media=\"z\"/></SegmentList>",
        "media=\"a\" ".repeat(n)
    ));
    let uris = mpd_uris(&text).unwrap();
    assert_eq!(uris.len(), n + 1);
    assert!(uris[..n].iter().all(|u| u.tag == uris[0].tag));
    assert_ne!(uris[n].tag, uris[0].tag);
}

/// Entrées hostiles : plage exacte ou refus, jamais une plage décalée.
#[covers("NET.DL.03")]
#[test]
fn hostile_xml_exact_or_refused() {
    // Formes admises : (corps, valeur telle qu'écrite, valeur lue).
    for (body, raw, value) in [
        (
            "<BaseURL><!-- é --> http://h/<![CDATA[a&b]]>/\n</BaseURL>",
            "<!-- é --> http://h/<![CDATA[a&b]]>/",
            "http://h/a&b/",
        ),
        (
            "<BaseURL>é/<!-- < -->x/</BaseURL>",
            "é/<!-- < -->x/",
            "é/x/",
        ),
        ("<BaseURL>a&#x2F;&amp;</BaseURL>", "a&#x2F;&amp;", "a/&"),
        ("<SegmentTemplate foo='é' media = 'a\"b'/>", "a\"b", "a\"b"),
        (
            "<d:BaseURL xmlns:d=\"urn:mpeg:dash:schema:mpd:2011\">日本/</d:BaseURL>",
            "日本/",
            "日本/",
        ),
    ] {
        // Un BOM gardé dans le texte ne décale rien.
        for bom in ["", "\u{feff}"] {
            let text = format!("{bom}{}", rep(body));
            let uris = mpd_uris(&text).unwrap();
            assert_eq!(uris.len(), 1, "{body}");
            let got = &text[uris[0].range.clone()];
            assert_eq!(got, raw);
            assert_eq!(
                uri_value(got, uris[0].attr.is_some()).as_deref(),
                Some(value)
            );
        }
    }
    // `BaseURL` vide, texte ordinaire d'une extension : aucune URI.
    for body in [
        "<BaseURL/><BaseURL> </BaseURL>",
        "<x:Foo xmlns:x=\"urn:x\" a=\"b:c\">d : e</x:Foo>",
    ] {
        assert_eq!(mpd_uris(&rep(body)).unwrap(), [], "{body}");
    }
    // Ce qu'un autre lecteur lirait et pas le modèle : rendu, distant.
    for (body, want) in [
        (
            "<x:BaseURL xmlns:x=\"urn:x\">../../etc</x:BaseURL>",
            &["../../etc"][..],
        ),
        (
            "<EventStream><Event><BaseURL>a</BaseURL><x xlink:href=\"b\"/></Event></EventStream>",
            &["a", "b"],
        ),
        (
            "<segmenturl media=\"a\"/><SegmentURL MEDIA=\"b\"/>",
            &["a", "b"],
        ),
        (
            "<x:Foo xmlns:x=\"urn:x\" a=\"FILE:/b\"> file:c <x:B/></x:Foo>",
            &["FILE:/b", "file:c"],
        ),
    ] {
        let text = rep(body);
        let uris = mpd_uris(&text).unwrap();
        assert!(uris.iter().all(|u| u.remote && u.base_chain.is_empty()));
        let got: Vec<&str> = uris.iter().map(|u| &text[u.range.clone()]).collect();
        assert_eq!(got, want, "{body}");
    }
    // Refus typés.
    let xml = |t: &str| matches!(mpd_uris(t), Err(DashError::Xml { .. }));
    for body in [
        "<BaseURL>a<b>c</b></BaseURL>",
        "<BaseURL><?p >../../etc/?></BaseURL>",
        "<SegmentTemplate media=../../etc/passwd />",
        "<SegmentTemplate media=\"a\" initialization/>",
        // « < » dans un attribut : interdit, un autre lecteur y verrait une balise.
        "<SegmentTemplate media=\"a<b\"/>",
        "<Foo a=\"<BaseURL>../../etc</BaseURL>\"/>",
        "<BaseURL>a</Location>",
        "<BaseURL>a",
    ] {
        assert!(xml(&rep(body)), "{body} : {:?}", mpd_uris(&rep(body)));
    }
    let whole = rep("<BaseURL>é/</BaseURL><SegmentTemplate media=\"é\"/>");
    for (cut, _) in whole.char_indices() {
        assert!(mpd_uris(&whole[..cut]).is_err(), "tronqué à {cut}");
    }
    assert!(xml(&format!(
        "{whole}<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\"/>"
    )));
    assert_eq!(
        mpd_uris(&format!("<!DOCTYPE MPD [<!ENTITY e \"x\">]>{whole}")),
        Err(DashError::Doctype { line: 1 })
    );
    assert!(matches!(
        mpd_uris("<svg/>"),
        Err(DashError::NotMpd { root }) if root == "svg"
    ));
}

/// Coût borné : trop de places d'URI, ou de Representations héritières, refusé par une borne
/// nommée ; annulation observée.
#[covers("NET.DL.03")]
#[test]
fn hostile_inheritance_bounded() {
    // K modèles hérités par R Representations : K × R paires.
    let (k, r) = (4_000, 4_000);
    let text = mpd(&format!(
        "<Period><AdaptationSet>{}{}</AdaptationSet></Period>",
        "<SegmentTemplate media=\"m\"/>".repeat(k),
        "<Representation id=\"0123456789\"/>".repeat(r)
    ));
    assert!(k * r * 10 > MAX_URI_SCOPE_BYTES);
    assert_eq!(
        mpd_uris(&text),
        Err(DashError::TooLarge {
            limit: "MAX_URI_SCOPE_BYTES"
        })
    );
    // Une liste héritée par R Representations à `BaseURL` propre : K × R places.
    let (k, r) = (2_000, 2_000);
    let text = mpd(&format!(
        "<Period><AdaptationSet><SegmentList>{}</SegmentList>{}</AdaptationSet></Period>",
        "<SegmentURL media=\"m\"/>".repeat(k),
        "<Representation><BaseURL>b/</BaseURL></Representation>".repeat(r)
    ));
    assert!(k * r > MAX_MPD_URIS);
    assert_eq!(
        mpd_uris(&text),
        Err(DashError::TooLarge {
            limit: "MAX_MPD_URIS"
        })
    );
    let mut asked = 0;
    let stop = &mut || {
        asked += 1;
        true
    };
    assert_eq!(mpd_uris_cancellable(&text, stop), None);
    assert_eq!(asked, 1);
}

/// L'extracteur et le modèle lisent le même MPD : sur tout le corpus DASH, chaque ressource du
/// modèle (init, segments, fichier d'une `BaseURL`) est une URI de l'extracteur développée.
#[covers("NET.DL.03")]
#[test]
fn extractor_and_model_agree_on_the_corpus() {
    let loc = Url::parse("http://h/c/manifest.mpd").unwrap();
    let mut entries = 0;
    for e in ma_testkit::all().iter().filter(|e| e.dash().is_some()) {
        entries += 1;
        let text = std::fs::read_to_string(ma_testkit::corpus_file(&e.name)).unwrap();
        let uris = mpd_uris(&text).unwrap();
        let value =
            |r: &std::ops::Range<usize>, attribute| uri_value(&text[r.clone()], attribute).unwrap();
        let base = |u: &MpdUri| {
            u.base_chain
                .iter()
                .fold(loc.clone(), |b, r| b.join(&value(r, false)).unwrap())
        };
        let (mpd, _) = parse(text.as_bytes(), &loc).unwrap();
        let mut segmenter = Segmenter::new(&mpd, &loc);
        let mut resources = 0;
        for (p, period) in (0u32..).zip(&mpd.periods) {
            for (s, set) in (0u32..).zip(&period.adaptation_sets) {
                for (r, rep) in (0u32..).zip(&set.representations) {
                    let it = segmenter
                        .segments(RepRef {
                            period: p,
                            set: s,
                            rep: r,
                        })
                        .unwrap();
                    let who = (
                        rep.id.clone().unwrap_or_else(|| r.to_string()),
                        rep.bandwidth,
                    );
                    // Vrai si une URI de l'extracteur désigne `want` pour cette Representation.
                    let found = |want: &Url, number: u64, time: u64| {
                        uris.iter().filter(|u| !u.remote).any(|u| {
                            let v = value(&u.range, u.attr.is_some());
                            let v = if u.template {
                                if !u.rep_scope.contains(&who) {
                                    return false;
                                }
                                let t = Template::parse(&v).unwrap();
                                t.expand(&who.0, number, who.1.unwrap_or(0), time).unwrap()
                            } else {
                                v
                            };
                            base(u).join(&v).unwrap() == *want
                        })
                    };
                    if let Some((u, _)) = it.init() {
                        assert!(found(&u, 0, 0), "{} : {u}", e.name);
                        resources += 1;
                    }
                    if it.base().is_some() {
                        assert!(found(it.base_url(), 0, 0), "{} : base", e.name);
                        resources += 1;
                    }
                    for seg in it.iter() {
                        assert!(
                            found(&seg.uri, seg.number.unwrap(), seg.time.unwrap_or(0)),
                            "{} : {}",
                            e.name,
                            seg.uri
                        );
                        resources += 1;
                    }
                }
            }
        }
        assert!(resources > 0, "{}", e.name);
    }
    assert!(entries >= 11, "{entries}");
}

/// Modèle dont un autre lecteur tirerait un chemin que nos Representations ne donnent pas.
#[covers("NET.DL.03")]
#[test]
fn doubtful_templates_are_flagged() {
    // Une seule valeur dangereuse suffit pour tout modèle à identifiant : l'une peut nommer l'autre.
    for (stray, want) in [
        ("<x:Representation xmlns:x=\"urn:x\" id=\"..\"/>", true),
        (
            "<x:Representation xmlns:x=\"urn:x\" id=\"$Bandwidth$\"/>",
            true,
        ),
        ("<REPRESENTATION ID=\"a/b\"/>", true),
        ("<Representation id=\"a\" id=\"..\"/>", true),
        ("<Representation id=\"a\" bandwidth=\"../..\"/>", true),
        // Lue par le modèle : dans `rep_scope`, à l'appelant de juger.
        ("<Representation id=\"..\" bandwidth=\"1\"/>", false),
        (
            "<x:Representation xmlns:x=\"urn:x\" id=\"v1\" bandwidth=\"5\"/>",
            false,
        ),
    ] {
        let text = mpd(&format!(
            "<Period><AdaptationSet><SegmentTemplate media=\"$RepresentationID$\" index=\"$Bandwidth$\" initialization=\"$Number$\"/>{stray}</AdaptationSet></Period>"
        ));
        let flags: Vec<bool> = mpd_uris(&text)
            .unwrap()
            .iter()
            .map(|u| u.doubtful)
            .collect();
        assert_eq!(flags, [want, want, false], "{stray}");
    }
}

/// Encodage déclaré que la lecture n'a pas suivi (déclaration trop longue) : refusé.
#[covers("NET.DL.03")]
#[test]
fn unread_encoding_refused() {
    let with = |decl: &str| format!("{decl}{}", mpd(""));
    let long = " ".repeat(600);
    let hidden = with(&format!("<?xml version=\"1.0\"{long} encoding=\"UTF-7\"?>"));
    assert_eq!(mpd_uris(&hidden), Err(DashError::Encoding));
    for name in ["UTF-8", "iso-8859-1", "utf-16"] {
        let text = with(&format!("<?xml version=\"1.0\" encoding=\"{name}\"?>"));
        assert_eq!(mpd_uris(&text), Ok(Vec::new()), "{name}");
    }
}
