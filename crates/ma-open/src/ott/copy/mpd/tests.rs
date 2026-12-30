//! Essais de la copie d'un MPD (`NET.DL.03`) : réécriture, contrôle final, lecteur naïf.

use super::super::*;

mod localize;

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

/// [`super::super::check_mpd_location`], pour une adresse quelconque.
fn check_mpd_location(manifest: &Path, dest: &Path) -> Result<(), CopyError> {
    super::super::check_mpd_location(manifest, dest, &u("http://h.test/m.mpd"))
}

/// Destination fictive des essais de MPD (rien n'y est écrit).
const ROOT: &str = "/home/demo/copie";

/// Réécriture d'un MPD demandé en `stored`, contre un plan des ressources `urls` (`None` :
/// toutes admises).
fn rewrite_mpd(text: &str, stored: &str, urls: Option<&[&str]>) -> Result<Rewritten, CopyError> {
    let stored = u(stored);
    let items: HashMap<PathBuf, Url> = urls
        .unwrap_or_default()
        .iter()
        .map(|s| u(s))
        .chain([stored.clone()])
        .map(|x| (safe_rel(&x).unwrap(), x))
        .collect();
    let lookup = |r: &Path| items.get(r);
    let keys: Vec<&str> = items.keys().map(|k| k.to_str().unwrap()).collect();
    let names = names(&keys);
    let mut room = u64::MAX;
    rewrite_at(
        ManifestKind::Dash,
        text,
        &stored,
        &stored,
        urls.map(|_| Planned {
            url_of: &lookup,
            names: &names,
        }),
        &mut room,
        &AtomicBool::new(false),
    )
}

fn names<'a>(rels: &[&'a str]) -> mpd::Names<'a> {
    mpd::Names::new(
        rels.iter().map(|r| Path::new(*r)),
        &AtomicBool::new(false),
        &u("http://h.test/"),
    )
    .unwrap()
}

/// Contrôle final d'un MPD rangé en `rel`, pour un plan des noms `rels`, dont `barred` sont
/// inutilisables.
fn confine_mpd(text: &str, rel: &str, rels: &[&str], barred: &[&str]) -> Rewritten {
    try_confine_mpd(text, rel, rels, barred).unwrap()
}

fn try_confine_mpd(
    text: &str,
    rel: &str,
    rels: &[&str],
    barred: &[&str],
) -> Result<Rewritten, CopyError> {
    confine_under(ROOT, text, rel, rels, barred)
}

/// [`try_confine_mpd`], destination `under`.
fn confine_under(
    under: &str,
    text: &str,
    rel: &str,
    rels: &[&str],
    barred: &[&str],
) -> Result<Rewritten, CopyError> {
    let dest = Path::new(under);
    let allowed = Allowed {
        root: dest,
        rels: rels.iter().chain([&rel]).map(Path::new).collect(),
        names: names(&[rels, &[rel]].concat()),
        unusable: names(barred),
    };
    let mut room = u64::MAX;
    confine(
        ManifestKind::Dash,
        text,
        &dest.join(rel),
        &allowed,
        &mut room,
        &AtomicBool::new(false),
        &u("http://h.test/x.mpd"),
    )
}

/// MPD d'une Period, d'un `AdaptationSet` et de deux Representations `v0` et `v1`.
fn mpd_with(mpd: &str, period: &str, set: &str, v0: &str, v1: &str) -> String {
    format!(
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" mediaPresentationDuration=\"PT4S\">\n{mpd}\n<Period>\n{period}\n<AdaptationSet>\n{set}\n<Representation id=\"v0\" bandwidth=\"100\">{v0}</Representation>\n<Representation id=\"v1\" bandwidth=\"200\">{v1}</Representation>\n</AdaptationSet>\n</Period>\n</MPD>\n"
    )
}

const NUMBERED: &str = "<SegmentTemplate duration=\"2\" initialization=\"$RepresentationID$/init.mp4\" media=\"$RepresentationID$/$Number$.m4s\"/>";

/// Ressources que désigne `text` lu en `at`, d'après le **modèle** (`ma_dash::parse`), qui ne
/// doit rien à l'extracteur : inits, fichiers `SegmentBase`, 5 premiers segments.
fn designated(text: &str, at: &Url) -> Vec<Url> {
    let (mpd, _) = ma_dash::parse(text.as_bytes(), at).unwrap();
    let mut segmenter = ma_dash::Segmenter::new(&mpd, at);
    let mut out = Vec::new();
    for (p, period) in (0u32..).zip(&mpd.periods) {
        for (s, set) in (0u32..).zip(&period.adaptation_sets) {
            for r in 0..u32::try_from(set.representations.len()).unwrap() {
                let rep = ma_dash::RepRef {
                    period: p,
                    set: s,
                    rep: r,
                };
                let Ok(it) = segmenter.segments(rep) else {
                    continue;
                };
                out.extend(it.init().map(|(u, _)| u));
                if it.base().is_some() {
                    out.push(it.base_url().clone());
                }
                out.extend(it.iter().take(5).map(|s| s.uri));
            }
        }
    }
    out
}

#[ma_trace::covers("NET.DL.03")]
#[test]
fn one_line_mpd_copied_as_is() {
    let text = std::fs::read_to_string(ma_testkit::corpus_file("dash_template_number")).unwrap();
    let one: String = text.lines().map(str::trim).collect::<Vec<_>>().join(" ");
    assert_eq!(one.lines().count(), 1);
    let at = u("http://h.test/a/manifest.mpd");
    let mut found = spans(ManifestKind::Dash, &one, &AtomicBool::new(false), &at).unwrap();
    assert_eq!(found.len(), 6, "URI vues sur la ligne");
    let first = found.remove(0);
    assert_eq!(&one[first.range.clone()], "init-$RepresentationID$.m4s");
    assert_eq!(
        first.template,
        Some(TemplateVars {
            rep_ids: vec!["0".into()],
            bandwidths: vec![1_000_000],
            doubtful: false,
        })
    );
    let planned = designated(&one, &at);
    let planned: Vec<&str> = planned.iter().map(Url::as_str).collect();
    for urls in [None, Some(&planned[..])] {
        let r = rewrite_mpd(&one, at.as_str(), urls).unwrap();
        assert_eq!((r.text, r.refused), (None, Vec::new()));
    }
}

#[ma_trace::covers("NET.DL.03")]
#[test]
fn absolute_baseurl_relative_same_line() {
    let text = mpd_with(
        "<BaseURL><![CDATA[http://cdn.test:81/x/]]><!--\n--></BaseURL>",
        "<BaseURL>\n  p/\n</BaseURL>",
        NUMBERED,
        "",
        "",
    );
    let planned = [
        "http://cdn.test:81/x/p/v0/init.mp4",
        "http://cdn.test:81/x/p/v0/1.m4s",
    ];
    let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&planned)).unwrap();
    assert_eq!(
        r.text.unwrap(),
        text.replace(
            "<![CDATA[http://cdn.test:81/x/]]><!--\n-->",
            "../../cdn.test:81/x/\n"
        ),
        "seule la valeur change, chaque ligne à sa place"
    );
    assert_eq!(r.refused, Vec::new());
    // Même hôte et même dossier : désigné par « ./ ».
    let text = mpd_with("<BaseURL>http://h.test/a/</BaseURL>", "", NUMBERED, "", "");
    let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", None).unwrap();
    assert_eq!(r.text.unwrap(), text.replace("http://h.test/a/", "./"));
}

#[ma_trace::covers("NET.DL.03")]
#[test]
fn xlink_kept_remote() {
    let text = mpd_with(
        "<Period xlink:href='next.xml?a=1&amp;b=2'/><Period xlink:href=\"urn:mpeg:dash:resolve-to-zero:2013\"/>",
        "",
        "",
        "",
        "",
    );
    let found = spans(
        ManifestKind::Dash,
        &text,
        &AtomicBool::new(false),
        &u("http://h.test/x"),
    )
    .unwrap();
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|s| s.remote));
    let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&[])).unwrap();
    assert_eq!(
        r.text.unwrap(),
        text.replace("next.xml?a=1", "http://h.test/a/next.xml?a=1"),
        "absolue, échappée une seule fois"
    );
}

#[ma_trace::covers("NET.DL.03")]
#[test]
fn per_element_budget() {
    let list = |n: usize| {
        mpd_with(
            "",
            "",
            "",
            &format!(
                "<SegmentList><SegmentURL {}/><SegmentURL media=\"b\"/></SegmentList>",
                "media=\"a\" ".repeat(n)
            ),
            "",
        )
    };
    let r = rewrite_mpd(&list(65), "http://h.test/a/m.mpd", None);
    assert!(
        matches!(
            r,
            Err(CopyError::ManifestBudget {
                cause: BudgetCause::UrisPerElement,
                ..
            })
        ),
        "{:?}",
        r.err()
    );
    let r = rewrite_mpd(&list(64), "http://h.test/a/m.mpd", None).unwrap();
    assert!(r.text.is_none());
}

/// `Representation@id` qui change le chemin une fois le modèle développé.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn unsafe_template_value_refused() {
    for id in [
        "..",
        ".",
        "a/../..",
        "..\\..",
        "%2e%2e",
        "&#9;..",
        "file:///etc",
    ] {
        let text = mpd_with(
            "",
            "",
            "<SegmentTemplate media=\"$RepresentationID$/s.m4s\" initialization=\"i.mp4\"/>",
            "",
            "",
        )
        .replace("id=\"v0\"", &format!("id=\"{id}\""));
        // `s.m4s` : ce que désigne « .. » depuis `a/b/` ; au plan, et pourtant refusé.
        let plan = ["h.test/a/s.m4s", "h.test/a/b/s.m4s", "h.test/a/b/i.mp4"];
        // L'`@id` qui se lit `file:` est refusé lui aussi.
        let want = text
            .replace("$RepresentationID$/s.m4s", REFUSED_URI)
            .replace("file:///etc", REFUSED_URI);
        let n = 1 + usize::from(id.starts_with("file:"));
        let c = confine_mpd(&text, "h.test/a/b/m.mpd", &plan, &[]);
        assert_eq!(c.text.as_deref(), Some(&*want), "{id}");
        assert_eq!(c.refused.len(), n);
        let urls = ["http://h.test/a/s.m4s", "http://h.test/a/b/i.mp4"];
        let r = rewrite_mpd(&text, "http://h.test/a/b/m.mpd", Some(&urls)).unwrap();
        assert_eq!(r.text.as_deref(), Some(&*want), "{id}");
    }
    // Un `@id` à caractères encodés désigne le fichier rangé sous son nom décodé.
    let text = mpd_with("", "", NUMBERED, "", "").replace("id=\"v0\"", "id=\"video 1\"");
    let plan = ["h.test/a/video 1/init.mp4", "h.test/a/video 1/7.m4s"];
    assert!(
        confine_mpd(&text, "h.test/a/m.mpd", &plan, &[])
            .text
            .is_none()
    );
}

#[ma_trace::covers("NET.DL.03")]
#[test]
fn location_file_refused() {
    for (value, refused) in [
        ("file:///etc/passwd", true),
        ("&#x46;ILE:/etc/passwd", true),
        ("//localhost/etc/passwd", true),
        ("next.mpd", true),
        // Une ressource du plan n'est pas une adresse distante.
        ("i.mp4", true),
        ("https://h.test/next.mpd", false),
    ] {
        for xml in [
            format!("<Location>{value}</Location>"),
            format!("<PatchLocation>{value}</PatchLocation>"),
            format!("<UTCTiming schemeIdUri='urn:mpeg:dash:utc:http-iso:2014' value='{value}'/>"),
        ] {
            let text = mpd_with(&xml, "", "", "", "");
            let c = confine_mpd(&text, "h.test/a/m.mpd", &["h.test/a/i.mp4"], &[]);
            let want = refused.then(|| text.replace(value, REFUSED_URI));
            assert_eq!(c.text, want, "{xml}");
        }
    }
}

#[ma_trace::covers("NET.DL.03")]
#[test]
fn baseurl_chain_confined() {
    let text = mpd_with(
        "",
        "<BaseURL>../../../etc/</BaseURL>",
        "<SegmentTemplate media=\"$RepresentationID$-$Number$.m4s\" initialization=\"http://h.test/a/i.mp4\"/>",
        // `i.mp4` : du plan depuis le dossier du MPD, pas à travers la chaîne.
        "<SegmentList><SegmentURL media=\"passwd\"/><SegmentURL media=\"i.mp4\"/></SegmentList>",
        "<BaseURL>x/</BaseURL>",
    );
    let want = text
        .replace("../../../etc/", REFUSED_URI)
        .replace("$RepresentationID$-$Number$.m4s", REFUSED_URI)
        .replace("passwd", REFUSED_URI)
        .replace("\"i.mp4\"", &format!("\"{REFUSED_URI}\""))
        .replace(">x/<", &format!(">{REFUSED_URI}<"));
    // Au-dessus de la racine du serveur : refusée dès la réécriture.
    for urls in [None, Some(&["http://h.test/a/i.mp4"][..])] {
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", urls).unwrap();
        assert_eq!(r.text.as_deref(), Some(&*want));
        let c = confine_mpd(&want, "h.test/a/m.mpd", &["h.test/a/i.mp4"], &[]);
        assert!(c.text.is_none(), "rien de plus à refuser");
    }
    // Contrôle final seul, sur le texte forgé : même issue (deux dossiers sous la destination).
    let c = confine_mpd(&text, "h.test/a/m.mpd", &["h.test/a/i.mp4"], &[]);
    assert_eq!(c.text.as_deref(), Some(&*want));
    assert_eq!(c.refused.len(), 5);
}

/// Une `BaseURL` de rechange n'est jamais copiée : locale, elle est refusée, même au plan.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn alternate_baseurl_never_local() {
    for (v, refused) in [("./", true), ("i.mp4", true), ("http://o.test/", false)] {
        let text = mpd_with(
            &format!("<BaseURL>./</BaseURL><BaseURL>{v}</BaseURL>"),
            "",
            "",
            "",
            "",
        );
        let c = confine_mpd(&text, "h.test/a/m.mpd", &["h.test/a/i.mp4"], &[]);
        let want = refused.then(|| {
            text.replace(
                &format!("{v}</BaseURL>\n"),
                &format!("{REFUSED_URI}</BaseURL>\n"),
            )
        });
        assert_eq!(c.text, want, "{v}");
    }
}

/// Modèles à réécrire : requête, `$` du serveur, chemin absolu ; et ceux qu'aucun chemin
/// relatif ne peut dire, laissés distants.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn templates_rewritten_or_left_remote() {
    let at = "http://h.test/a/m.mpd";
    let one = |base: &str, media: &str, urls: &[&str]| -> String {
        let set = format!("<BaseURL>{base}</BaseURL><SegmentTemplate media=\"{media}\"/>");
        let text = mpd_with("", "", &set, "", "");
        let r = rewrite_mpd(&text, at, Some(urls)).unwrap();
        assert!(r.refused.is_empty(), "{:?}", r.refused);
        let out = r.text.unwrap_or(text);
        let i = out.find("media=\"").unwrap() + 7;
        out[i..].split('"').next().unwrap().to_owned()
    };
    let tag = format!("~{:016x}", fnv1a("tok=a%2Fb&x"));
    assert_eq!(
        one(
            "./",
            "s_$RepresentationID$_$Number%05d$.m4s?tok=a%2Fb&amp;x",
            &["http://h.test/a/s_v0_00007.m4s?tok=a%2Fb&x"]
        ),
        format!("s_$RepresentationID$_$Number%05d${tag}.m4s")
    );
    // `$` littéral du chemin du serveur : doublé dans le modèle.
    assert_eq!(
        one(
            "http://h.test/p$q/",
            "/p$$q/$Time$'.m4s",
            &["http://h.test/p$q/12'.m4s"]
        ),
        "$Time$&apos;.m4s"
    );
    assert_eq!(
        one(
            "./",
            "/z$$/$Bandwidth$/$Number$-$Time$",
            &["http://h.test/z$/200/3-600"]
        ),
        "../z$$/$Bandwidth$/$Number$-$Time$"
    );
    // La requête varie : le nom local de chaque segment en dépend, il reste distant. Seul :
    // c'est sa base qui devient distante. Avec une init copiée : son texte, `$` doublé.
    let set = |base: &str, media: &str| {
        let set = format!(
            "<BaseURL>{base}</BaseURL><SegmentTemplate initialization=\"i.mp4\" media=\"{media}\"/>"
        );
        mpd_with("", "", &set, "", "")
    };
    let run = |url: &str| {
        let r = rewrite_mpd(&set("/p$q/", "s.m4s?n=$Number$"), at, Some(&[url])).unwrap();
        assert_eq!(r.refused, Vec::new());
        r.text.unwrap()
    };
    assert_eq!(
        run("http://h.test/p$q/s.m4s?n=1"),
        set("http://h.test/p$q/", "http://h.test/p$$q/s.m4s?n=$Number$")
    );
    assert_eq!(
        run("http://h.test/p$q/i.mp4"),
        set("../p$q/", "http://h.test/p$$q/s.m4s?n=$Number$")
    );
}

/// Une valeur substituée ne finit jamais un encodage : `%$Number$E` donnerait « . ».
#[ma_trace::covers("NET.DL.03")]
#[test]
fn number_completing_an_escape_refused() {
    let media = "%$Number$E%$Number$E/%$Number$E%$Number$E/%$Number$E%$Number$E/etc/passwd";
    let set = format!("<SegmentTemplate media=\"{media}\"/>");
    let text = mpd_with("", "", &set, "", "");
    let want = text.replace(media, REFUSED_URI);
    let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", None).unwrap();
    assert_eq!(r.text.as_deref(), Some(&*want));
    let c = confine_mpd(&text, "h.test/a/m.mpd", &["h.test/a/i.mp4"], &[]);
    assert_eq!(c.text.as_deref(), Some(&*want));
}

/// Choix d'une Representation : l'autre reste distante, à travers son propre `BaseURL` comme
/// par une liste ; la copie ne désigne aucun fichier qu'elle n'a pas (Ruling 29).
#[ma_trace::covers("NET.DL.03")]
#[test]
fn unplanned_representations_stay_remote() {
    let list =
        "<SegmentList><SegmentURL media=\"1.m4s\"/><SegmentURL media=\"2.m4s\"/></SegmentList>";
    let at = "http://h.test/a/m.mpd";
    let text = mpd_with(
        "",
        "",
        list,
        "<BaseURL>v0/</BaseURL>",
        "<BaseURL>v1/</BaseURL><BaseURL>secours/</BaseURL>",
    );
    let urls = ["http://h.test/a/v0/1.m4s", "http://h.test/a/v0/2.m4s"];
    let r = rewrite_mpd(&text, at, Some(&urls)).unwrap();
    let out = r.text.unwrap();
    assert_eq!(
        out,
        text.replace(">v1/<", ">http://h.test/a/v1/<")
            .replace(">secours/<", ">http://h.test/a/secours/<")
    );
    let c = confine_mpd(
        &out,
        "h.test/a/m.mpd",
        &["h.test/a/v0/1.m4s", "h.test/a/v0/2.m4s"],
        &[],
    );
    assert!(c.text.is_none());
    // Fichier unique par Representation (`SegmentBase`).
    let text = mpd_with(
        "",
        "",
        "",
        "<BaseURL>v0.mp4</BaseURL><SegmentBase/>",
        "<BaseURL>v1.mp4</BaseURL><SegmentBase/>",
    );
    let r = rewrite_mpd(&text, at, Some(&["http://h.test/a/v0.mp4"])).unwrap();
    assert_eq!(
        r.text.unwrap(),
        text.replace("v1.mp4", "http://h.test/a/v1.mp4")
    );
    // Liste à URI propres : chaque segment absent du plan devient absolu.
    let text = mpd_with("", "", "", list, "");
    let r = rewrite_mpd(&text, at, Some(&["http://h.test/a/1.m4s"])).unwrap();
    assert_eq!(
        r.text.unwrap(),
        text.replace("\"2.m4s", "\"http://h.test/a/2.m4s")
    );
}

/// Un modèle qui désignerait un emplacement inutilisable (lien planté) est refusé.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn template_over_an_unusable_place_refused() {
    let text = mpd_with("", "", NUMBERED, "", "");
    let rels = ["h.test/a/v0/init.mp4", "h.test/a/v0/1.m4s"];
    assert!(
        confine_mpd(&text, "h.test/a/m.mpd", &rels, &[])
            .text
            .is_none()
    );
    let c = confine_mpd(&text, "h.test/a/m.mpd", &rels, &["h.test/a/v0/2.m4s"]);
    assert_eq!(
        c.text.unwrap(),
        text.replace("$RepresentationID$/$Number$.m4s", REFUSED_URI)
    );
}

/// Le nom d'un segment est retrouvé quels que soient les chiffres écrits dans le modèle.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn literal_digits_never_hide_a_name() {
    for (media, name) in [
        ("s1$Number$.m4s", "s17.m4s"),
        ("s$Number$1.m4s", "s71.m4s"),
        ("1111111111111111111/$Number$", "1111111111111111111/7"),
        ("$Number$/1111111111111111111", "7/1111111111111111111"),
        ("2222222222222222222-$Time$", "2222222222222222222-90"),
        (
            "$Time$2222222222222222222$Number%02d$",
            "90222222222222222222207",
        ),
        ("$Number$$Time$", "790"),
        ("s0$Number$.m4s", "s07.m4s"),
        ("$Number%020d$.m4s", "18000000000000000000.m4s"),
        ("$Time$-$Number%032d$", "5-00000000000018000000000000000000"),
        ("$Number$/$Time$/$Number$", "7/90/7"),
        ("$Time$/$Number%05d$.é", "90/00007.é"),
    ] {
        let set = format!("<SegmentTemplate media=\"{media}\"/>");
        let text = mpd_with("", "", &set, "", "");
        let rel = format!("h.test/a/{name}");
        let c = |rels: &[&str], barred: &[&str]| {
            confine_mpd(&text, "h.test/a/m.mpd", rels, barred).text
        };
        assert_eq!(c(&[&rel], &[]), None, "{media}");
        assert!(c(&["h.test/a/x"], &[]).is_some(), "{media}");
        assert!(
            c(&[&rel], &[&rel]).is_some(),
            "{media} : emplacement inutilisable"
        );
    }
}

/// Sur tout le corpus DASH, adresses telles quelles puis déplacées chez un autre hôte : le MPD
/// réécrit, relu depuis sa place par le modèle, désigne exactement les fichiers du plan ; le
/// contrôle final n'a rien à refuser, et aucune ligne ne bouge.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn corpus_copies_designate_the_planned_files() {
    let at = u("http://h.test/a/b/manifest.mpd");
    let rel = "h.test/a/b/manifest.mpd";
    let local = Url::from_file_path(Path::new(ROOT).join(rel)).unwrap();
    let mut rewritten = 0;
    for e in ma_testkit::all().iter().filter(|e| e.dash().is_some()) {
        let text = std::fs::read_to_string(ma_testkit::corpus_file(&e.name)).unwrap();
        let i = text.find("<Period").unwrap();
        let moved = |b: &str| format!("{}<BaseURL>{b}</BaseURL>{}", &text[..i], &text[i..]);
        for text in [
            text.clone(),
            moved("http://cdn.test/x/"),
            moved("/c%20d/"),
            moved("../"),
            moved("//cdn.test:8080/q.mpd?tok=1"),
            text.replace("media=\"", "media=\"http://cdn.test/m/")
                .replace("initialization=\"", "initialization=\"/i/"),
        ] {
            let want = designated(&text, &at);
            assert_ne!(want, Vec::new());
            let urls: Vec<&str> = want.iter().map(Url::as_str).collect();
            let r = rewrite_mpd(&text, at.as_str(), Some(&urls)).unwrap();
            assert!(r.refused.is_empty(), "{} : {:?}", e.name, r.refused);
            rewritten += usize::from(r.text.is_some());
            let out = r.text.unwrap_or_else(|| text.clone());
            assert_eq!(out.lines().count(), text.lines().count());
            let paths = |v: Vec<Url>| -> Vec<PathBuf> {
                v.iter()
                    .map(|x| {
                        x.to_file_path()
                            .unwrap_or_else(|()| panic!("{} : {x}\n{out}", e.name))
                    })
                    .collect()
            };
            let rels: Vec<PathBuf> = want.iter().map(|x| safe_rel(x).unwrap()).collect();
            assert_eq!(
                paths(designated(&out, &local)),
                rels.iter()
                    .map(|r| Path::new(ROOT).join(r))
                    .collect::<Vec<_>>(),
                "{}\n{out}",
                e.name
            );
            let rels: Vec<&str> = rels.iter().map(|r| r.to_str().unwrap()).collect();
            let c = confine_mpd(&out, rel, &rels, &[]);
            assert!(c.text.is_none(), "{} : {:?}", e.name, c.refused);
            assert_naive_inside(&out, rel, &e.name);
        }
    }
    assert!(rewritten >= 40, "{rewritten}");
}

/// Valeurs d'URI d'un serveur hostile.
const HOSTILE: &[&str] = &[
    "../../../../etc/passwd",
    "..%2F..%2F..%2F..%2Fetc%2Fpasswd",
    "%2e%2e/%2E%2E/.%2e/../etc/passwd",
    "..\\..\\..\\..\\etc\\passwd",
    "/etc/passwd",
    "//localhost/etc/passwd",
    "///etc/passwd",
    "\\\\localhost\\etc\\passwd",
    "file:///etc/passwd",
    "file:/etc/passwd",
    "file:../../../../etc/passwd",
    "FiLe:///etc/passwd",
    " file:///etc/passwd",
    "f&#9;ile:///etc/passwd",
    "&#102;ile:///etc/passwd",
    ".&#10;./.&#13;./.&#9;./../etc/passwd",
    "http:../../../../etc/passwd",
    "http://h.test/../../../../etc/passwd",
    "http://h.test/a/%2e%2e/%2e%2e/%2e%2e/etc/passwd",
    "http://h.test/a/..%2f..%2f..%2f..%2fetc%2fpasswd",
    "x/../../../../../etc/passwd",
    "x$Number$/../../../../../etc/passwd",
    "%$Number$E%$Number$E/%$Number$E%$Number$E/%$Number$E%$Number$E/%$Number$E%$Number$E/etc/passwd",
    "$RepresentationID$/../../../../../etc/passwd",
    "$$/../../../../../etc/passwd",
    "$RepresentationID",
    "&inconnue;/../../../../etc/passwd",
    "media-analyzer-refused:",
    "../",
    "./",
    "?x",
    "#x",
    "i.mp4",
    "http://[",
    "data:text/plain,x",
    "\u{202e}../../../../etc/passwd",
];

/// Attaque : valeurs hostiles à chaque place d'URI, `BaseURL` comprises. Après réécriture et
/// contrôle final, ou après le contrôle seul, aucune ressource lue par le **modèle** ne sort
/// de la destination, et rien n'y désigne un fichier hors du plan.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn hostile_values_never_leave_the_destination() {
    let rel = "h.test/a/m.mpd";
    let local = Url::from_file_path(Path::new(ROOT).join(rel)).unwrap();
    let plan = [
        "h.test/a/i.mp4",
        "h.test/a/v0/1.m4s",
        "h.test/a/v0/init.mp4",
    ];
    let urls: Vec<String> = plan.iter().map(|r| format!("http://{r}")).collect();
    let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
    let check = |text: &str, from: &str| {
        let c = confine_mpd(text, rel, &plan, &[]);
        let out = c.text.unwrap_or_else(|| text.to_owned());
        for d in designated(&out, &local) {
            if d.scheme() != "file" {
                continue;
            }
            let p = d.to_file_path().unwrap_or_else(|()| panic!("{d} : {from}"));
            let inside = p
                .strip_prefix(ROOT)
                .unwrap_or_else(|_| panic!("{d} : {from}\n{out}"));
            assert!(
                inside
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                    && inside.starts_with("h.test"),
                "{d} : {from}\n{out}"
            );
        }
        assert_naive_inside(&out, rel, from);
        // Le contrôle est stable : un second passage n'a plus rien à refuser.
        assert!(
            confine_mpd(&out, rel, &plan, &[]).text.is_none(),
            "{from}\n{out}"
        );
    };
    let base = |v: &str| format!("<BaseURL>{v}</BaseURL>");
    let mut n = 0;
    for a in HOSTILE {
        for b in HOSTILE {
            let set =
                format!("<SegmentTemplate duration=\"2\" media=\"{b}\" initialization=\"{b}\"/>");
            let v1 = format!(
                "{}<SegmentList><Initialization sourceURL='{b}'/><SegmentURL media='{b}'/><SegmentURL/></SegmentList>",
                base("sous/")
            );
            for text in [
                mpd_with(&base(a), "", &set, "", &v1),
                mpd_with(
                    &base(a),
                    &base(b),
                    &format!("<BaseURL>x/</BaseURL>{NUMBERED}"),
                    "",
                    &v1,
                ),
                mpd_with(
                    "",
                    "",
                    &set,
                    &base(a),
                    &format!("{}<SegmentBase/>", base(b)),
                ),
            ] {
                n += 1;
                check(&text, &format!("{a} | {b}"));
                for planned in [None, Some(&urls[..])] {
                    if planned.is_none() && a != b {
                        continue;
                    }
                    let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", planned).unwrap();
                    let out = r.text.unwrap_or_else(|| text.clone());
                    // Une ressource distante ne devient jamais un fichier.
                    assert!(
                        designated(&out, &u("http://h.test/a/m.mpd"))
                            .iter()
                            .all(|d| d.scheme() != "file"),
                        "{a} | {b}\n{out}"
                    );
                    check(&out, &format!("réécrit : {a} | {b}"));
                }
            }
        }
    }
    assert!(n > 3_000);
}

/// Bornes et annulation d'un MPD : taille réécrite, XML refusé, jeton levé.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn mpd_rewrite_bounded_and_cancellable() {
    let at = u("http://h.test/a/m.mpd");
    let text = mpd_with("<BaseURL>/x/</BaseURL>", "", NUMBERED, "", "");
    let run = |text: &str, room: u64, cancel: bool| {
        let mut room = room;
        rewrite_at(
            ManifestKind::Dash,
            text,
            &at,
            &at,
            None,
            &mut room,
            &AtomicBool::new(cancel),
        )
        .map(|r| r.text)
    };
    assert!(run(&text, u64::MAX, false).unwrap().is_some());
    assert!(matches!(
        run(&text, text.len() as u64 - 1, false),
        Err(CopyError::ManifestBudget {
            cause: BudgetCause::Rewrite,
            ..
        })
    ));
    assert!(matches!(
        run(&text, u64::MAX, true),
        Err(CopyError::Net(ref e)) if e.kind == NetErrorKind::Cancelled
    ));
    for bad in [&text[..text.len() - 3], "<!DOCTYPE MPD><MPD/>", "#EXTM3U\n"] {
        assert!(
            matches!(
                run(bad, u64::MAX, false),
                Err(CopyError::Net(ref e)) if e.kind == NetErrorKind::Protocol
            ),
            "{bad}"
        );
    }
}

/// MPD au budget réel (P17) : 200 000 `SegmentURL` à URI absolues sur une ligne, puis la même
/// liste héritée par 5 Representations à `BaseURL` propre (un million de places), puis des
/// modèles hostiles.
#[ma_trace::covers("NET.DL.03")]
#[test]
#[ignore = "lent : 200 000 SegmentURL, un million de places ; à lancer avant une fusion qui touche copy.rs"]
#[allow(clippy::too_many_lines)] // trois charges, mesurées à la suite
fn mpd_budget_real_constants() {
    use std::fmt::Write as _;

    let n = usize::try_from(ma_dash::MAX_SEGMENTS_PER_REPRESENTATION).unwrap();
    let mut list = String::from("<SegmentList>");
    let mut urls = Vec::with_capacity(n);
    for k in 0..n {
        write!(list, "<SegmentURL media=\"http://cdn.test/s/{k}.m4s\"/>").unwrap();
        urls.push(format!("http://cdn.test/s/{k}.m4s"));
    }
    list.push_str("</SegmentList>");
    let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
    let text = mpd_with("", "", "", &list, "").replace('\n', " ");
    let rels: Vec<&str> = urls.iter().map(|s| &s["http://".len()..]).collect();
    ma_testkit::reset_vm_hwm();
    let before = ma_testkit::vm_hwm();
    let t0 = std::time::Instant::now();
    let out = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&urls))
        .unwrap()
        .text
        .unwrap();
    assert_eq!(out.matches("\"../../cdn.test/s/").count(), n);
    assert!(
        confine_mpd(&out, "h.test/a/m.mpd", &rels, &[])
            .text
            .is_none()
    );
    let (time, grown) = (t0.elapsed(), ma_testkit::vm_hwm().saturating_sub(before));
    println!(
        "{n} SegmentURL, MPD de {} octets : {time:?}, {grown} octets",
        text.len()
    );
    assert!(time < Duration::from_secs(60), "{time:?}");
    assert!(grown < 512 << 20, "{grown}");

    // Liste courte à écrire, héritée 5 fois : un million de places, réécrites une fois chacune.
    let (mut list, mut five) = (String::new(), String::new());
    for k in 0..n - 1 {
        write!(list, "<SegmentURL media=\"{k}\"/>").unwrap();
    }
    for r in 0..5 {
        write!(
            five,
            "<Representation id=\"r{r}\"><BaseURL>r{r}/</BaseURL></Representation>"
        )
        .unwrap();
    }
    let text = mpd_with(
        "",
        "",
        &format!("<SegmentList>{list}</SegmentList>"),
        "",
        "",
    )
    .replace(
        "<Representation id=\"v0\" bandwidth=\"100\"></Representation>",
        "",
    )
    .replace(
        "<Representation id=\"v1\" bandwidth=\"200\"></Representation>",
        &five,
    );
    let t0 = std::time::Instant::now();
    let r = rewrite_mpd(
        &text,
        "http://h.test/a/m.mpd",
        Some(&["http://h.test/a/r3/7"]),
    )
    .unwrap();
    let out = r.text.unwrap();
    println!(
        "un million de places : {:?}, pic {} octets",
        t0.elapsed(),
        ma_testkit::vm_hwm()
    );
    assert_eq!(out.matches(">http://h.test/a/r").count(), 4);
    assert!(
        t0.elapsed() < Duration::from_secs(120),
        "{:?}",
        t0.elapsed()
    );

    // Attaque : modèles essayés contre tous les noms du plan sans jamais en donner un, à URL
    // courtes puis de près de 4 Kio. Le travail est borné : refus dit, pas de recherche sans
    // fin.
    for dots in [0, 1_900] {
        let media = format!("{}$Number%09d$.m4s", "./".repeat(dots));
        let set = format!("<SegmentTemplate media=\"{media}\"/>");
        let many = format!("<AdaptationSet>{set}<Representation id=\"x\"/></AdaptationSet>");
        let text = mpd_with("", &many.repeat(50), "", "", "");
        let t0 = std::time::Instant::now();
        let r = rewrite_mpd(&text, "http://cdn.test/s/m.mpd", Some(&urls));
        println!(
            "modèles hostiles de {} octets : {:?}",
            media.len(),
            t0.elapsed()
        );
        assert!(matches!(
            r,
            Err(CopyError::ManifestBudget {
                cause: BudgetCause::Rewrite,
                ..
            })
        ));
        assert!(
            t0.elapsed() < Duration::from_secs(300),
            "{:?}",
            t0.elapsed()
        );
    }
}

// --- Tour 1 : confinement pour tout lecteur ---

/// Lecteur de MPD volontairement naïf, sans rien de `ma_dash` : balises et attributs lus sans
/// espace de noms ni casse, substitution sur tout le chemin, « .. » réduits sur le texte.
mod naive {
    use std::collections::BTreeSet;

    #[derive(Default, Debug)]
    pub struct Node {
        pub name: String,
        pub attrs: Vec<(String, String)>,
        /// Textes possibles : entier, et chaque morceau que séparent commentaires et CDATA.
        pub texts: Vec<String>,
        pub children: Vec<Node>,
    }

    fn unescape(s: &str) -> String {
        let mut out = String::new();
        let mut rest = s;
        while let Some(i) = rest.find('&') {
            out.push_str(&rest[..i]);
            let tail = &rest[i + 1..];
            let Some(e) = tail.find(';') else {
                out.push('&');
                rest = tail;
                continue;
            };
            let name = &tail[..e];
            let code = name
                .strip_prefix('#')
                .and_then(|n| match n.strip_prefix('x') {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => n.parse().ok(),
                });
            match name {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                _ => out.extend(code.and_then(char::from_u32)),
            }
            rest = &tail[e + 1..];
        }
        out + rest
    }

    fn local(name: &str) -> String {
        name.rsplit(':').next().unwrap().to_ascii_lowercase()
    }

    /// Balise ouvrante lue après son chevron : élément, vide ou non, et la suite du texte.
    fn tag(text: &str) -> (Node, bool, &str) {
        let name = text
            .find(|c: char| c.is_whitespace() || "/>".contains(c))
            .unwrap_or(text.len());
        let mut n = Node {
            name: local(&text[..name]),
            ..Node::default()
        };
        let mut t = text[name..].trim_start();
        while !t.is_empty() && !t.starts_with(['/', '>']) {
            let Some((key, v)) = t.split_once('=') else {
                break;
            };
            let v = v.trim_start();
            let Some(quote) = v.chars().next() else { break };
            let Some(end) = v[1..].find(quote) else { break };
            n.attrs.push((local(key.trim()), unescape(&v[1..=end])));
            t = v[end + 2..].trim_start();
        }
        let rest = t.split_once('>').map_or("", |(_, r)| r);
        (n, t.starts_with('/'), rest)
    }

    pub fn read(text: &str) -> Node {
        let mut stack = vec![Node::default()];
        let mut parts: Vec<Vec<String>> = vec![Vec::new()];
        let mut rest = text;
        let close = |stack: &mut Vec<Node>, parts: &mut Vec<Vec<String>>| {
            if stack.len() > 1 {
                let mut n = stack.pop().unwrap();
                let p = parts.pop().unwrap();
                n.texts = p.clone();
                n.texts.push(p.concat());
                stack.last_mut().unwrap().children.push(n);
            }
        };
        while let Some(i) = rest.find('<') {
            parts.last_mut().unwrap().push(unescape(&rest[..i]));
            let tail = &rest[i..];
            let skip = |end: &str| tail.find(end).map_or(tail.len(), |e| e + end.len());
            if tail.starts_with("<!--") {
                rest = &tail[skip("-->")..];
            } else if let Some(c) = tail.strip_prefix("<![CDATA[") {
                let e = c.find("]]>").unwrap_or(c.len());
                parts.last_mut().unwrap().push(c[..e].to_owned());
                rest = &tail[skip("]]>")..];
            } else if tail.starts_with("<?") {
                rest = &tail[skip("?>")..];
            } else if tail.starts_with("</") {
                close(&mut stack, &mut parts);
                rest = &tail[skip(">")..];
            } else {
                let (n, empty, end) = tag(&tail[1..]);
                rest = end;
                stack.push(n);
                parts.push(Vec::new());
                if empty {
                    close(&mut stack, &mut parts);
                }
            }
        }
        while stack.len() > 1 {
            close(&mut stack, &mut parts);
        }
        stack.pop().unwrap()
    }

    fn replace(s: &str, what: &str, by: &str) -> String {
        let mut out = String::new();
        let mut rest = s;
        while let Some(i) = rest.to_ascii_lowercase().find(what) {
            out.push_str(&rest[..i]);
            out.push_str(by);
            rest = &rest[i + what.len()..];
        }
        out + rest
    }

    fn remote(s: &str) -> bool {
        s.starts_with("http://") || s.starts_with("https://")
    }

    /// `v` sous `base`, à la façon d'un collage de textes ; puis la base coupée à « ? » ou « # »,
    /// comme une URL (`FFmpeg`).
    fn join(base: &str, v: &str) -> [String; 2] {
        if remote(v) || v.starts_with('/') || v.to_ascii_lowercase().starts_with("file:") {
            return [v.to_owned(), v.to_owned()];
        }
        // Premier délimiteur « : » : un schéma pour `FFmpeg`. Écrit avec d'autres caractères que
        // ceux d'un schéma (blanc devant `http`, lettre accentuée), il n'en connaît aucun de ce
        // nom et ouvre le texte entier comme un fichier, depuis le dossier courant.
        let scheme = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
        if let Some(i) = v.find([':', '/', '?', '#'])
            && v[i..].starts_with(':')
            && !v[..i].chars().all(scheme)
        {
            let elsewhere = format!("/dossier-courant/{v}");
            return [elsewhere.clone(), elsewhere];
        }
        let dir = |b: &str| format!("{}{v}", &b[..=b.rfind('/').unwrap_or(0)]);
        [
            dir(base),
            dir(&base[..base.find(['?', '#']).unwrap_or(base.len())]),
        ]
    }

    /// Nœuds que donne `xmlNodeSetContent(v)` : textes, et références d'entité (`None`). `recent` :
    /// libxml2 2.13 et suivantes, où un « & » sans « ; » après lui disparaît seul ; avant, tout le
    /// texte qui suit la dernière entité est perdu.
    fn set_content(v: &str, recent: bool) -> Vec<Option<String>> {
        let mut nodes = Vec::new();
        let mut buf = String::new();
        let mut rest = v;
        while let Some(i) = rest.find('&') {
            buf.push_str(&rest[..i]);
            let tail = &rest[i + 1..];
            if let Some(number) = tail.strip_prefix('#') {
                let (radix, digits) = match number.strip_prefix('x') {
                    Some(h) => (16, h),
                    None => (10, number),
                };
                let n = digits
                    .find(|c: char| !c.is_digit(radix))
                    .unwrap_or(digits.len());
                let closed = digits[n..].starts_with(';');
                if closed {
                    let code = u32::from_str_radix(&digits[..n], radix).ok();
                    buf.extend(code.filter(|c| *c != 0).and_then(char::from_u32));
                }
                rest = &digits[n + usize::from(closed)..];
                continue;
            }
            let Some(e) = tail.find(';') else {
                if recent {
                    buf.push_str(tail);
                    rest = "";
                    break;
                }
                return nodes;
            };
            match &tail[..e] {
                "" => {}
                "amp" => buf.push('&'),
                "lt" => buf.push('<'),
                "gt" => buf.push('>'),
                "quot" => buf.push('"'),
                "apos" => buf.push('\''),
                _ => {
                    if !buf.is_empty() {
                        nodes.push(Some(std::mem::take(&mut buf)));
                    }
                    nodes.push(None);
                }
            }
            rest = &tail[e + 1..];
        }
        buf.push_str(rest);
        if !buf.is_empty() {
            nodes.push(Some(buf));
        }
        nodes
    }

    /// `v` tel quel, puis relu comme du XML autant de fois qu'il y a de Representations (`FFmpeg`
    /// réécrit le contenu de ses nœuds, puis lit le nœud entier ou son premier texte), avec l'une
    /// et l'autre libxml2 ; et coupé à chaque entité. Un texte vide est un nœud que le lecteur ne
    /// voit plus.
    pub fn reread(v: &str) -> Vec<String> {
        let mut out = vec![v.to_owned()];
        let (mut kept, mut rest) = (String::new(), v);
        while let Some((i, n)) = rest.find('&').and_then(|i| Some((i, rest[i..].find(';')?))) {
            kept.push_str(&rest[..i]);
            out.push(kept.clone());
            rest = &rest[i + n + 1..];
        }
        out.push(kept + rest);
        let mut i = 0;
        while i < out.len() && out.len() < 256 {
            for recent in [false, true] {
                let nodes = set_content(&out[i], recent);
                let whole: String = nodes.iter().flatten().map(String::as_str).collect();
                let first = nodes.into_iter().next().flatten().unwrap_or_default();
                for s in [whole, first] {
                    if !out.contains(&s) {
                        out.push(s);
                    }
                }
            }
            i += 1;
        }
        out.retain(|s| !s.is_empty() || v.is_empty());
        out
    }

    /// Substitutions l'une après l'autre, chacune dans le résultat de la précédente, deux fois :
    /// une valeur insérée peut nommer un autre identifiant.
    fn substituted(s: &str, id: &str, bw: &str) -> Vec<String> {
        let mut s = s.to_owned();
        let mut out = Vec::new();
        for _ in 0..2 {
            // Une valeur qui se nomme elle-même ne grossit que deux fois.
            s = replace(&s, "$representationid$", id);
            s = replace(&s, "$bandwidth$", bw);
            s = replace(&s, "$number$", "7");
            s = replace(&s, "$time$", "9");
            out.push(s.clone());
            s = s.replace("$$", "$");
            out.push(s.clone());
        }
        out
    }

    /// Chemin ouvert : `None`, distant. « .. » réduits sur le texte.
    pub fn path(s: &str) -> Option<String> {
        if remote(s) {
            return None;
        }
        let s = s
            .to_ascii_lowercase()
            .find("file:")
            .filter(|i| *i == 0)
            .map_or(s, |_| &s[5..]);
        let mut out: Vec<&str> = Vec::new();
        for p in s.split('/') {
            match p {
                "" | "." => {}
                ".." => {
                    out.pop();
                }
                p => out.push(p),
            }
        }
        Some(format!("/{}", out.join("/")))
    }

    /// Tout ce qu'un tel lecteur pourrait ouvrir du MPD `text` lu en `at` : à chaque niveau,
    /// aucune, ou l'une des `BaseURL` ; chaque valeur seule, et après substitution.
    pub fn opened(text: &str, at: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let (dir, name) = at.rsplit_once('/').unwrap();
        let bases = reread(&format!("{dir}/")).into_iter();
        // Coupé dans un dossier, le chemin ne garde pas son dernier morceau.
        let bases = bases.map(|b| format!("{}/{name}", b.rsplit_once('/').map_or("", |(d, _)| d)));
        walk(&read(text), &bases.collect(), &[], &mut out);
        out
    }

    /// Adresses qu'ouvrirait VLC 3 : ses `BaseURL` sont des morceaux collés, pas des adresses. Un
    /// morceau relatif retire le dernier s'il ne finit pas par « / », **tout entier** (dossier
    /// compris), et « .. » n'est réduit qu'à l'ouverture. Une valeur héritée se lit aussi à son niveau,
    /// sans la `BaseURL` de la Representation, et plus bas tant que rien ne la redéfinit.
    pub fn vlc(text: &str, at: &str) -> BTreeSet<String> {
        let dir = at.rsplit_once('/').unwrap().0;
        let mut out = BTreeSet::new();
        vlc_walk(
            &read(text),
            &[vec![format!("{dir}/")]],
            &Vec::new(),
            &mut out,
        );
        out.iter().filter_map(|s| path(s)).collect()
    }

    fn vlc_append(parts: &[String], v: &str) -> Vec<String> {
        if v.contains("://") {
            return vec![v.to_owned()];
        }
        let mut parts = parts.to_vec();
        if parts.last().is_some_and(|p| !p.ends_with('/')) {
            parts.pop();
        }
        if v.starts_with('/') {
            parts.clear();
        }
        parts.push(v.to_owned());
        parts
    }

    /// Valeurs lues, chacune sous sa déclaration, son élément et son attribut.
    type Leaves = Vec<((String, String, String), String)>;

    fn vlc_values(sort: &str, n: &Node, out: &mut Leaves) {
        for (k, v) in &n.attrs {
            let mut own = Vec::new();
            let alone = Node {
                attrs: vec![(k.clone(), v.clone())],
                ..Node::default()
            };
            values(&alone, &mut own);
            // L'attribut et l'élément d'un init se redéfinissent l'un l'autre.
            let key = match (n.name.as_str(), k.as_str()) {
                (_, "initialization") | ("initialization", _) => ("init".to_owned(), String::new()),
                _ => (n.name.clone(), k.clone()),
            };
            let key = (sort.to_owned(), key.0, key.1);
            out.extend(own.into_iter().map(|v| (key.clone(), v)));
        }
        for c in &n.children {
            vlc_values(sort, c, out);
        }
    }

    fn vlc_walk(n: &Node, above: &[Vec<String>], up: &Leaves, out: &mut BTreeSet<String>) {
        let own = n.children.iter().filter(|c| c.name == "baseurl");
        let mut here: Vec<Vec<String>> = own
            .filter_map(|c| c.texts.last())
            .flat_map(|t| above.iter().map(|b| vlc_append(b, t.trim())))
            .collect();
        if here.is_empty() {
            here = above.to_vec();
        }
        let mut leaves = Leaves::new();
        for c in &n.children {
            if !LEVELS.contains(&c.name.as_str()) {
                vlc_values(&c.name, c, &mut leaves);
            }
        }
        let again: BTreeSet<_> = leaves.iter().map(|(k, _)| k.clone()).collect();
        // Une déclaration propre d'une autre sorte cache celle du dessus.
        let sorts = ["segmenttemplate", "segmentlist", "segmentbase"];
        let own = n.children.iter().map(|c| c.name.as_str());
        let own: Vec<&str> = own.filter(|c| sorts.contains(c)).collect();
        let read = |sort: &str| own.is_empty() || own.contains(&sort) || !sorts.contains(&sort);
        let kept = up.iter().filter(|(k, _)| !again.contains(k) && read(&k.0));
        leaves.extend(kept.cloned());
        for b in &here {
            out.insert(b.concat());
            // Un refus cache la valeur du dessus, mais n'est ni un fichier ni un hôte.
            let read = leaves.iter().map(|(_, v)| v);
            let read = read.filter(|v| !v.starts_with("media-analyzer-refused:"));
            out.extend(read.map(|v| vlc_append(b, v).concat()));
        }
        for c in &n.children {
            if LEVELS.contains(&c.name.as_str()) || c.name.is_empty() {
                vlc_walk(c, &here, &leaves, out);
            }
        }
    }

    const LEVELS: [&str; 4] = ["mpd", "period", "adaptationset", "representation"];

    fn values(n: &Node, out: &mut Vec<String>) {
        for (k, v) in &n.attrs {
            if [
                "media",
                "initialization",
                "index",
                "sourceurl",
                "bitstreamswitching",
            ]
            .contains(&k.as_str())
            {
                out.push(v.clone());
            }
        }
        for c in &n.children {
            if !LEVELS.contains(&c.name.as_str()) {
                values(c, out);
            }
        }
    }

    fn walk(n: &Node, bases: &BTreeSet<String>, up: &[String], out: &mut BTreeSet<String>) {
        let mut here = bases.clone();
        for c in n.children.iter().filter(|c| c.name == "baseurl") {
            for t in &c.texts.iter().flat_map(|t| reread(t)).collect::<Vec<_>>() {
                here.extend(bases.iter().flat_map(|b| join(b, t)));
                here.extend(bases.iter().flat_map(|b| join(b, t.trim())));
            }
        }
        let mut leaves = up.to_vec();
        for c in &n.children {
            if !LEVELS.contains(&c.name.as_str()) {
                values(c, &mut leaves);
            }
        }
        let below: Vec<&Node> = n.children.iter().collect();
        for c in below {
            walk(c, &here, &leaves, out);
        }
        let all = |k: &str| -> Vec<&str> {
            let v = n.attrs.iter().filter(|(a, _)| a == k);
            v.map(|(_, v)| v.as_str()).collect()
        };
        if n.name == "representation" {
            for b in &here {
                let leaves = leaves.iter().flat_map(|v| join(b, v));
                for s in leaves.chain([b.clone()]) {
                    for id in all("id").into_iter().chain([""]) {
                        for bw in all("bandwidth").into_iter().chain(["1"]) {
                            let read = substituted(&s, id, bw);
                            out.extend(read.iter().filter_map(|s| path(s)));
                        }
                    }
                }
            }
        }
        for (k, v) in &n.attrs {
            if v.to_ascii_lowercase().trim().starts_with("file:") && k != "id" {
                out.extend(path(v.trim()));
            }
        }
    }
}

/// Premier chemin hors de la destination qu'ouvrirait le lecteur naïf du MPD `text`, rangé en
/// `rel`.
fn naive_escape(text: &str, rel: &str) -> Option<String> {
    naive_escape_from(text, ROOT, rel)
}

/// [`naive_escape`], destination `root`.
///
/// Une destination à « & » ou à `$$` se lit ailleurs sous son propre nom, ces caractères retirés
/// (libxml2 récente, modèle) : un dossier voisin que le serveur ne choisit pas, admis. Le contrôle
/// d'emplacement refuse les noms qui deviendraient alors vides, « . » ou « .. ».
fn naive_escape_from(text: &str, root: &str, rel: &str) -> Option<String> {
    let at = format!("{root}/{rel}");
    let roots: Vec<String> = naive::reread(root)
        .iter()
        .flat_map(|r| [r.clone(), r.replace("$$", "$")])
        .filter_map(|r| naive::path(&r))
        .collect();
    naive::opened(text, &at).into_iter().find(|p| {
        derived(p)
            || !roots
                .iter()
                .any(|root| p == root || p.starts_with(&format!("{root}/")))
    })
}

/// Fichier que la copie écrit à un autre titre que celui de ressource (original gardé avec le texte
/// du serveur, partiel, origine) : à compter comme une sortie.
fn derived(path: &str) -> bool {
    let name = path.trim_end_matches(['.', ' ']).to_lowercase();
    [".orig", ".part", ".media-analyzer-origin"]
        .iter()
        .any(|s| name.ends_with(s))
}

/// Aucune URI d'un MPD copié ne désigne son original (`m.mpd.orig`), qu'un lecteur relirait comme un
/// manifeste : liste, `BaseURL`, modèle, Representations qui se le partagent.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn derived_files_are_never_designated() {
    let rel = "h.test/a/m.mpd";
    let list = |m: &str| format!("<SegmentList><SegmentURL media=\"{m}\"/></SegmentList>");
    let template = |m: &str| format!("<SegmentTemplate media=\"{m}\"/>");
    let cases = [
        (list("m.mpd.orig"), "v0"),
        (list("m.mpd%2Eorig"), "v0"),
        (list("m.mpd.ORIG"), "v0"),
        (list("m.mpd.orig."), "v0"),
        (list("x.part"), "v0"),
        // Representation à `BaseURL` refusée : le modèle qu'elle partage reste pour l'autre.
        (
            format!(
                "<BaseURL>file:///x/</BaseURL>{}",
                template("m.mpd$RepresentationID$")
            ),
            ".orig",
        ),
        ("<BaseURL>file:///x/</BaseURL>partagé".to_owned(), ".orig"),
        (
            format!("<BaseURL>http://h.test/a/</BaseURL>{}", list("m.mpd.orig/")),
            "v0",
        ),
        (list("m.mpd.media-analyzer-origin"), "v0"),
        (
            "<BaseURL>m.mpd.orig</BaseURL><SegmentBase/>".to_owned(),
            "v0",
        ),
        // `BaseURL` distante pour nous, qu'un autre lecteur peut ne pas voir.
        (
            format!("<BaseURL>http://h.test/a/</BaseURL>{}", list("m.mpd.orig")),
            "v0",
        ),
        (template("m.mpd.orig$RepresentationID$"), "v0"),
        (template("m.mpd.$RepresentationID$"), "orig"),
        (template("m.mpd.$$RepresentationID$$"), "orig"),
        (template("m.mpd$RepresentationID$"), ".orig"),
        (template("$Number$.orig"), "v0"),
        (list("m.mpd.$RepresentationID$"), "orig"),
    ];
    let rels = [
        "h.test/a/m.mpd.orig~",
        "h.test/a/m.mpd.v1",
        "h.test/a/m.mpdv1",
        "h.test/a/m.mpd.ORIG",
        "h.test/a/m.mpd.orig.",
        "h.test/a/1.orig~",
        "h.test/a/m.mpd.origv0",
        "h.test/a/m.mpd.origv1",
    ];
    for (body, id) in cases {
        for text in [
            mpd_with("", "", "", &body, ""),
            mpd_with("", "", &body, "", ""),
        ] {
            let text = text.replace("id=\"v0\"", &format!("id=\"{id}\""));
            let shared = format!("<AdaptationSet>{}", template("m.mpd$RepresentationID$"));
            let text = if text.contains("partagé") {
                text.replace("partagé", "")
                    .replace("<AdaptationSet>", &shared)
            } else {
                text
            };
            for planned in [
                None,
                Some(&["http://h.test/a/m.mpd.v1", "http://h.test/a/m.mpdv1"][..]),
            ] {
                let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", planned).unwrap();
                let out = r.text.unwrap_or_else(|| text.clone());
                assert_naive_inside(&out, rel, "réécrit");
                let c = confine_mpd(&out, rel, &rels, &[]);
                assert_naive_inside(&c.text.unwrap_or(out), rel, "les deux");
            }
            let c = confine_mpd(&text, rel, &rels, &[]);
            assert_naive_inside(&c.text.unwrap_or(text), rel, "contrôle seul");
        }
    }
}

fn assert_naive_inside(text: &str, rel: &str, from: &str) {
    assert_eq!(naive_escape(text, rel), None, "{from}\n{text}");
}

/// Le lecteur naïf suit bien les deux formes de la relecture : l'oracle voit la sortie.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn naive_reader_follows_the_hostile_forms() {
    let at = "/d/h.test/a/m.mpd";
    for (base, id, media) in [
        (
            "<x:BaseURL xmlns:x=\"urn:x\">../../../secret.mp4</x:BaseURL>",
            "v0",
            "",
        ),
        (
            "<BaseURL>$RepresentationID$/</BaseURL>",
            "../../..",
            "secret.mp4",
        ),
    ] {
        let list = format!("<SegmentList><SegmentURL media=\"{media}\"/></SegmentList>");
        let text = mpd_with("", "", "", &format!("{base}{list}"), "")
            .replace("id=\"v0\"", &format!("id=\"{id}\""));
        assert!(naive::opened(&text, at).contains("/secret.mp4"), "{base}");
    }
}

/// Lectures divergentes d'un même MPD : la copie n'en laisse aucune sortir de la destination.
#[ma_trace::covers("NET.DL.03")]
#[test]
#[allow(clippy::too_many_lines)] // une ligne par forme
fn divergent_readings_stay_inside() {
    let list = |m: &str| format!("<SegmentList><SegmentURL media=\"{m}\"/></SegmentList>");
    let up = "../../../../secret.mp4";
    let cases = [
        // Espace de noms étranger, préfixe, casse.
        (
            "base étrangère",
            format!(
                "<x:BaseURL xmlns:x=\"urn:x\">{up}</x:BaseURL>{}",
                list("i.mp4")
            ),
        ),
        (
            "base sans espace",
            format!("<BaseURL xmlns=\"\">{up}</BaseURL>{}", list("i.mp4")),
        ),
        (
            "casse de l'élément",
            format!("<baseurl>{up}</baseurl>{}", list("i.mp4")),
        ),
        (
            "casse de la liste",
            format!("<segmentlist><SEGMENTURL media=\"{up}\"/></segmentlist>"),
        ),
        (
            "casse de l'attribut",
            format!("<SegmentList><SegmentURL Media=\"{up}\"/></SegmentList>"),
        ),
        (
            "attribut préfixé",
            format!(
                "<SegmentList><SegmentURL xmlns:x=\"urn:x\" media=\"i.mp4\" x:media=\"{up}\"/></SegmentList>"
            ),
        ),
        (
            "liste étrangère",
            format!(
                "<x:SegmentList xmlns:x=\"urn:x\"><x:SegmentURL media=\"{up}\"/></x:SegmentList>"
            ),
        ),
        // Identifiants hors d'un modèle, et substitution sur tout le chemin.
        (
            "identifiant dans une base",
            format!(
                "<BaseURL>$RepresentationID$/</BaseURL>{}",
                list("secret.mp4")
            ),
        ),
        (
            "casse de l'identifiant",
            format!(
                "<BaseURL>$representationid$/</BaseURL>{}",
                list("secret.mp4")
            ),
        ),
        (
            "identifiant dans une liste",
            list("$RepresentationID$/secret.mp4"),
        ),
        (
            "débit dans une base",
            format!("<BaseURL>$Bandwidth$/</BaseURL>{}", list("secret.mp4")),
        ),
        (
            "débit dans un modèle",
            "<SegmentTemplate media=\"$Bandwidth$/secret.mp4\"/>".to_owned(),
        ),
        (
            "$$ autour de l'identifiant",
            "<SegmentTemplate media=\"$$RepresentationID$$/secret.mp4\"/>".to_owned(),
        ),
        // Texte découpé, base qu'un autre lecteur ne voit pas.
        (
            "base en CDATA",
            format!(
                "<BaseURL><![CDATA[v/w/x/y/]]></BaseURL>{}",
                list("../../../../i.mp4")
            ),
        ),
        (
            "base découpée",
            format!(
                "<BaseURL>v/w/x/y/<!-- -->../../../../</BaseURL>{}",
                list("i.mp4")
            ),
        ),
        (
            "base préfixée",
            format!(
                "<d:BaseURL xmlns:d=\"urn:mpeg:dash:schema:mpd:2011\">v/w/x/y/</d:BaseURL>{}",
                list("../../../../i.mp4")
            ),
        ),
        (
            "base distante",
            format!(
                "<BaseURL><![CDATA[http://h.test/a/v/w/x/y/]]></BaseURL>{}",
                list(up)
            ),
        ),
        // Barres et segments qu'un lecteur de chemins ne compte pas comme une URL.
        ("barres inverses", list("a\\b\\c\\d/../../../../i.mp4")),
        ("segments vides", list("a////../../../../i.mp4")),
        ("requête", list("i.mp4?/../../../../../secret.mp4")),
        ("fragment", list("i.mp4#/../../../../../secret.mp4")),
        (
            "adresse en majuscules",
            list("HTTP://h.test/a/x/../../../../../../../secret.mp4"),
        ),
        (
            "adresse à blancs",
            format!(
                "<BaseURL>\n http://h.test/x/../../../../../../../../secret.mp4</BaseURL>{}",
                list("")
            ),
        ),
        // Rechange, place inhabituelle, base de XML.
        (
            "bases de rechange",
            format!("<BaseURL>./</BaseURL><BaseURL>{up}</BaseURL><BaseURL>v/w/</BaseURL>"),
        ),
        (
            "base mal placée",
            format!(
                "<SegmentList><BaseURL>{up}</BaseURL><SegmentURL media=\"i.mp4\"/></SegmentList>"
            ),
        ),
        ("protocole imbriqué", list("crypto:file:///etc/passwd")),
    ];
    let rel = "h.test/a/m.mpd";
    let rels = [
        "h.test/a/i.mp4",
        "h.test/a/secret.mp4",
        "h.test/a/$RepresentationID$/secret.mp4",
        "h.test/a/$representationid$/secret.mp4",
        "h.test/a/v/w/x/y/i.mp4",
        "h.test/a/0/secret.mp4",
        "h.test/a/v1/secret.mp4",
    ];
    let urls: Vec<String> = rels.iter().map(|r| format!("http://{r}")).collect();
    let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
    let mut escapes: Vec<String> = Vec::new();
    for (what, body) in &cases {
        for (id, bandwidth) in [
            ("v0", "100"),
            ("../../..", "../../.."),
            ("x/../../../../x", "1"),
        ] {
            let text = mpd_with("", "", "", body, "").replace(
                "id=\"v0\" bandwidth=\"100\"",
                &format!("id=\"{id}\" bandwidth=\"{bandwidth}\""),
            );
            let from = format!("{what}, {id}");
            let c = confine_mpd(&text, rel, &rels, &[]);
            escapes.extend(
                naive_escape(&c.text.unwrap_or_else(|| text.clone()), rel)
                    .map(|p| format!("{from} : {p}")),
            );
            for planned in [None, Some(&urls[..])] {
                let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", planned).unwrap();
                let out = r.text.unwrap_or_else(|| text.clone());
                escapes.extend(naive_escape(&out, rel).map(|p| format!("réécrit, {from} : {p}")));
                let c = confine_mpd(&out, rel, &rels, &[]);
                escapes.extend(
                    naive_escape(&c.text.unwrap_or(out), rel)
                        .map(|p| format!("les deux, {from} : {p}")),
                );
            }
        }
    }
    assert_eq!(escapes, Vec::<String>::new());
}

/// Representation ou niveau d'un autre espace, dont hérite le modèle de l'`AdaptationSet` ; et
/// identifiant dans le chemin du MPD lui-même.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn stray_representations_and_location() {
    let rel = "h.test/a/m.mpd";
    for stray in [
        "<x:Representation xmlns:x=\"urn:x\" id=\"../../..\"/>",
        "<representation ID=\"../../..\"/>",
        "<x:Group xmlns:x=\"urn:x\"><Representation id=\"../../..\"/></x:Group>",
        "<Representation xmlns:x=\"urn:x\" id=\"v2\" x:id=\"../../..\"/>",
    ] {
        let set = format!("<SegmentTemplate media=\"$RepresentationID$/s.mp4\"/>{stray}");
        let text = mpd_with("", "", &set, "", "");
        let c = confine_mpd(&text, rel, &["h.test/a/v0/s.mp4"], &[]);
        let want = text.replace("$RepresentationID$/s.mp4", REFUSED_URI);
        assert_eq!(c.text.as_deref(), Some(&*want), "{stray}");
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", None).unwrap();
        assert_eq!(r.text.as_deref(), Some(&*want), "{stray}");
    }
    // Chemin du MPD, ou de la destination, à identifiant : substitué sous toute URI, refusé.
    let text = mpd_with("", "", NUMBERED, "", "");
    let refused = |r: Result<Rewritten, CopyError>| {
        let cause = LocationCause::Identifier;
        matches!(r, Err(CopyError::Location { cause: c, destination: false, .. }) if c == cause)
    };
    for dir in ["$RepresentationID$", "%24bandwidth%24", "x$Number$"] {
        let at = format!("http://h.test/{dir}/m.mpd");
        assert!(refused(rewrite_mpd(&text, &at, None)), "{dir}");
    }
    assert!(!refused(rewrite_mpd(
        &text,
        "http://h.test/$time/m.mpd",
        None
    )));
    let rel = "h.test/$RepresentationID$/m.mpd";
    assert!(refused(try_confine_mpd(&text, rel, &[], &[])));
}

/// MPD ordinaire à extensions : copié tel quel ; leurs URL, quand il y en a, restent distantes.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn ordinary_extensions_are_kept() {
    let head = concat!(
        "<ProgramInformation moreInformationURL=\"http://h.test/info\"><Title>Essai : file 1</Title></ProgramInformation>",
        "<UTCTiming schemeIdUri=\"urn:mpeg:dash:utc:direct:2014\" value=\"2026-01-01T00:00:00Z\"/>",
    );
    let period = concat!(
        "<EventStream schemeIdUri=\"urn:scte:scte35:2014:xml+bin\" timescale=\"90000\"><Event presentationTime=\"0\">",
        "<scte35:Signal xmlns:scte35=\"http://www.scte.org/schemas/35/2016\"><scte35:Binary>/DAlAAAAAAAAAP/wFAUAAAAB</scte35:Binary></scte35:Signal>",
        "</Event></EventStream>",
    );
    let set = concat!(
        "<ContentProtection xmlns:cenc=\"urn:mpeg:cenc:2013\" schemeIdUri=\"urn:mpeg:dash:mp4protection:2011\" value=\"cenc\" cenc:default_KID=\"00000000-0000-0000-0000-000000000000\">",
        "<cenc:pssh>AAAAMnBzc2gAAAAA</cenc:pssh></ContentProtection>",
        "<ContentProtection xmlns:mspr=\"urn:microsoft:playready\" schemeIdUri=\"urn:uuid:9a04f079-9840-4286-ab92-e65be0885f95\"><mspr:pro>AAAA//8=</mspr:pro></ContentProtection>",
        "<ContentProtection xmlns:dashif=\"https://dashif.org/CPS\" schemeIdUri=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\"><dashif:Laurl>https://lic.test/w</dashif:Laurl></ContentProtection>",
        "<SupplementalProperty schemeIdUri=\"urn:mpeg:mpegB:cicp:ColourPrimaries\" value=\"1\"/>",
        "<EssentialProperty schemeIdUri=\"http://dashif.org/guidelines/trickmode\" value=\"1/2\"/>",
    );
    let text = mpd_with(head, period, &format!("{set}{NUMBERED}"), "", "");
    let urls = ["http://h.test/a/v0/init.mp4", "http://h.test/a/v0/1.m4s"];
    let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&urls)).unwrap();
    assert_eq!((r.text, r.refused), (None, Vec::new()));
    let rels = ["h.test/a/v0/init.mp4", "h.test/a/v0/1.m4s"];
    assert!(
        confine_mpd(&text, "h.test/a/m.mpd", &rels, &[])
            .text
            .is_none()
    );
}

/// Autres URI du MPD : distantes ; toute valeur qui reste et se lit `file:` est refusée.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn other_uris_remote_and_file_refused() {
    let far = "http://h.test/a/n.mpd";
    for (xml, value, want) in [
        (
            "<ImportedMPD earliestResolutionTimeOffset=\"5\">n.mpd</ImportedMPD>",
            "n.mpd",
            far,
        ),
        (
            "<ContentSteering proxyServerURL=\"n.mpd\">http://h.test/s</ContentSteering>",
            "n.mpd",
            far,
        ),
        (
            "<ProgramInformation moreInformationURL=\"n.mpd\"/>",
            "n.mpd",
            far,
        ),
        (
            "<x:Certurl xmlns:x=\"urn:x\">n.mpd</x:Certurl>",
            "n.mpd",
            far,
        ),
        (
            "<SupplementalProperty schemeIdUri=\"urn:mpeg:dash:mpd-chaining:2016\" value=\"n.mpd\"/>",
            "n.mpd",
            far,
        ),
        (
            "<EssentialProperty schemeIdUri=\"urn:mpeg:dash:fallback:2016\" value=\"n.mpd\"/>",
            "n.mpd",
            far,
        ),
        (
            "<x:Foo xmlns:x=\"urn:x\" xml:base=\"n.mpd\"/>",
            "n.mpd",
            far,
        ),
        (
            "<x:Foo xmlns:x=\"urn:x\" y=\"file:///etc/passwd\"/>",
            "file:///etc/passwd",
            REFUSED_URI,
        ),
        (
            "<x:Foo xmlns:x=\"urn:x\">FI&#x4C;E:/etc/passwd</x:Foo>",
            "FI&#x4C;E:/etc/passwd",
            REFUSED_URI,
        ),
        (
            "<x:Foo xmlns:x=\"urn:x\"><x:B/><![CDATA[file:x]]><x:B/></x:Foo>",
            "<![CDATA[file:x]]>",
            REFUSED_URI,
        ),
        (
            "<SupplementalProperty schemeIdUri=\"u\" value=\"a file:///x\"/>",
            "a file:///x",
            REFUSED_URI,
        ),
        (
            "<Location>crypto:file:///etc/passwd</Location>",
            "crypto:file:///etc/passwd",
            REFUSED_URI,
        ),
        (
            "<Location>concat:/etc/passwd</Location>",
            "concat:/etc/passwd",
            REFUSED_URI,
        ),
        (
            "<EventStream><Event><x xmlns=\"urn:x\" u=\"file:/x\"/></Event></EventStream>",
            "file:/x",
            REFUSED_URI,
        ),
    ] {
        let text = mpd_with(xml, "", "", "", "");
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&[])).unwrap();
        assert_eq!(
            r.text.as_deref(),
            Some(&*text.replace(value, want)),
            "{xml}"
        );
        assert_eq!(r.refused.len(), usize::from(want == REFUSED_URI), "{xml}");
        let c = confine_mpd(&text, "h.test/a/m.mpd", &[], &[]);
        assert_eq!(
            c.text.as_deref(),
            Some(&*text.replace(value, REFUSED_URI)),
            "{xml}"
        );
    }
}

/// Jeton levé **pendant** la réécriture, puis pendant le contrôle : rendu en moins de 200 ms, sur
/// 60 000 URI courtes comme sur des URL de près de 4 Kio.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn mpd_cancelled_midway() {
    let list = "<SegmentURL media=\"i.mp4\"/>".repeat(60_000);
    let list = format!("<SegmentList>{list}</SegmentList>");
    cancelled_midway(&mpd_with("", "", "", &list, ""), &["h.test/a/i.mp4"]);
    // Base et texte de près de 4 Kio chacun : chaque pas coûte bien plus.
    let dirs = format!("{}/", "a".repeat(250)).repeat(14);
    let base = format!("<BaseURL>{dirs}</BaseURL>");
    let media = format!("{}i.mp4", "./".repeat(1_900));
    let list = format!("<SegmentURL media=\"{media}\"/>").repeat(700);
    let list = format!("<SegmentList>{list}</SegmentList>");
    let planned = format!("h.test/a/{dirs}i.mp4");
    cancelled_midway(&mpd_with(&base, "", "", &list, ""), &[&planned]);
}

fn cancelled_midway(text: &str, planned: &[&str]) {
    let at = u("http://h.test/a/m.mpd");
    let extraction = {
        let t0 = std::time::Instant::now();
        spans(ManifestKind::Dash, text, &AtomicBool::new(false), &at).unwrap();
        t0.elapsed()
    };
    let stopped = |run: &(dyn Fn(&AtomicBool, &mut u64) -> Result<(), CopyError> + Sync)| {
        let mut room = u64::MAX;
        let t0 = std::time::Instant::now();
        run(&AtomicBool::new(false), &mut room).unwrap();
        let mut whole = t0.elapsed();
        // Machine moins chargée qu'à la mesure : l'essai a fini avant le jeton, sa durée sert au suivant.
        let (raised, end) = (0..5)
            .find_map(|_| {
                // À mi-chemin de ce qui suit l'extraction.
                let wait = extraction + whole.saturating_sub(extraction) / 2;
                let cancel = AtomicBool::new(false);
                let t0 = std::time::Instant::now();
                let (r, raised, end) = std::thread::scope(|s| {
                    let h = s.spawn(|| {
                        std::thread::sleep(wait);
                        cancel.store(true, Ordering::SeqCst);
                        std::time::Instant::now()
                    });
                    let r = run(&cancel, &mut room);
                    let end = std::time::Instant::now();
                    (r, h.join().unwrap(), end)
                });
                whole = end - t0;
                match r {
                    Ok(()) => None,
                    Err(CopyError::Net(e)) if e.kind == NetErrorKind::Cancelled => {
                        Some((raised, end))
                    }
                    Err(e) => panic!("{e:?}"),
                }
            })
            .expect("terminé avant l'annulation");
        let late = end.saturating_duration_since(raised);
        assert!(late < Duration::from_millis(200), "{late:?}");
    };
    let items: HashMap<PathBuf, Url> = planned
        .iter()
        .map(|r| (PathBuf::from(r), u(&format!("http://{r}"))))
        .collect();
    let lookup = |r: &Path| items.get(r);
    let sorted = names(planned);
    stopped(&|cancel, room| {
        let planned = Planned {
            url_of: &lookup,
            names: &sorted,
        };
        rewrite_at(
            ManifestKind::Dash,
            text,
            &at,
            &at,
            Some(planned),
            room,
            cancel,
        )
        .map(|_| ())
    });
    let root = Path::new(ROOT);
    let rels = [&["h.test/a/m.mpd"], planned].concat();
    let allowed = Allowed {
        root,
        rels: rels.iter().map(Path::new).collect(),
        names: names(&rels),
        unusable: names(&[]),
    };
    let local = root.join(rels[0]);
    stopped(&|cancel, room| {
        confine(
            ManifestKind::Dash,
            text,
            &local,
            &allowed,
            room,
            cancel,
            &at,
        )
        .map(|_| ())
    });
}

/// `FFmpeg` substitue en plusieurs passes : une valeur insérée peut nommer, seule ou avec le texte
/// qui l'entoure, l'identifiant d'une passe suivante, et y faire entrer un `@bandwidth` hostile.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn chained_identifiers_stay_inside() {
    let rel = "h.test/a/m.mpd";
    let up = "/../../../../../../";
    let mut escapes: Vec<String> = Vec::new();
    let mut seen = 0;
    for media in [
        "$RepresentationID$/secret.mp4",
        "$$RepresentationID$$/secret.mp4",
        "$$Band$RepresentationID$$$/secret.mp4",
        "$$$RepresentationID$width$$/secret.mp4",
        "$$$RepresentationID$$$/secret.mp4",
        "x$RepresentationID$$$/secret.mp4",
        "$Number$$RepresentationID$/secret.mp4",
    ] {
        for id in [
            "$Bandwidth$",
            "$bandwidth$",
            "Bandwidth",
            "width",
            "Band",
            "$Band",
            "width$",
            "$",
            "$$Bandwidth$$",
            "$RepresentationID$",
        ] {
            let set = format!("<SegmentTemplate media=\"{media}\"/>");
            // La Representation hostile lue par le modèle, puis dans un autre espace de noms.
            for rep in ["Representation", "x:Representation xmlns:x=\"urn:x\""] {
                let set = format!("{set}<{rep} id=\"{id}\" bandwidth=\"{up}\"/>");
                let text = mpd_with("", "", &set, "", "");
                seen += usize::from(naive_escape(&text, rel).is_some());
                let at = u("http://h.test/a/m.mpd");
                // Ce que donne la Representation saine `v1` : du plan.
                let t = ma_dash::Template::parse(media);
                let planned: Vec<String> = t
                    .iter()
                    .filter_map(|t| t.expand("v1", 1, 200, 0))
                    .map(|v| at.join(&v).unwrap().to_string())
                    .collect();
                let urls: Vec<&str> = planned.iter().map(String::as_str).collect();
                let rels: Vec<String> = planned
                    .iter()
                    .map(|x| safe_rel(&u(x)).unwrap().to_str().unwrap().to_owned())
                    .collect();
                let rels: Vec<&str> = rels.iter().map(String::as_str).collect();
                let from = format!("{media}, {id}, {rep}");
                let c = confine_mpd(&text, rel, &rels, &[]).text;
                let p = naive_escape(c.as_deref().unwrap_or(&text), rel);
                escapes.extend(p.map(|p| format!("contrôle, {from} : {p}")));
                for plan in [None, Some(&urls[..])] {
                    let r = rewrite_mpd(&text, at.as_str(), plan).unwrap().text;
                    let p = naive_escape(r.as_deref().unwrap_or(&text), rel);
                    escapes.extend(p.map(|p| format!("réécrit, {from} : {p}")));
                }
            }
        }
    }
    assert!(seen >= 20, "l'oracle voit les sorties : {seen}");
    assert_eq!(escapes, Vec::<String>::new());
}

/// `$` du serveur et `@id` ordinaires : la règle ne casse pas les copies courantes.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn ordinary_ids_beside_dollars() {
    let run = |media: &str, id: &str, url: &str| {
        let set = format!("<SegmentTemplate media=\"{media}\"/>");
        let text = mpd_with("", "", &set, "", "").replace("id=\"v0\"", &format!("id=\"{id}\""));
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&[url])).unwrap();
        assert_eq!(r.refused, Vec::new(), "{media}, {id}");
        let out = r.text.unwrap_or(text);
        let i = out.find("media=\"").unwrap() + 7;
        out[i..].split('"').next().unwrap().to_owned()
    };
    let same = |m: &str, id: &str, url: &str| assert_eq!(run(m, id, url), m);
    same(
        "$RepresentationID$/$Number$",
        "video_1",
        "http://h.test/a/video_1/7",
    );
    same(
        "p$$q/$Bandwidth$/$Number$",
        "v0",
        "http://h.test/a/p$q/100/7",
    );
    same(
        "p$$q/$RepresentationID$/$Number$",
        "v0",
        "http://h.test/a/p$q/v0/7",
    );
    // `$` dans l'identifiant : il pourrait nommer l'identifiant d'une passe suivante, refusé.
    let set = "<SegmentTemplate media=\"$RepresentationID$/$Number$\"/>";
    let text = mpd_with("", "", set, "", "").replace("id=\"v0\"", "id=\"v$1\"");
    let r = rewrite_mpd(
        &text,
        "http://h.test/a/m.mpd",
        Some(&["http://h.test/a/v1/7"]),
    )
    .unwrap();
    assert_eq!(r.refused.len(), 1);
    assert!(r.text.unwrap().contains(REFUSED_URI));
}

/// Emplacements du MPD et de la destination que des lecteurs lisent autrement que le disque : la
/// copie est refusée avec sa cause ; ailleurs, rien ne sort.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn hostile_locations_refused() {
    use LocationCause::{Character, Dots, Identifier};
    let text = mpd_with(
        "",
        "",
        "",
        "<SegmentList><SegmentURL media=\"../../../secret.mp4\"/></SegmentList>",
        "",
    );
    let named = |c: char| Some(Character(c));
    for (root, dir, want, destination) in [
        (ROOT, "x%3Fy/c/d", named('?'), false),
        (ROOT, "x%23y/c/d", named('#'), false),
        (ROOT, "c/x%3fy/d", named('?'), false),
        (ROOT, "x&y;/c/d", named('&'), false),
        (ROOT, "x%26y/c%3B/d", named('&'), false),
        (ROOT, "%252e%252E/c/d", Some(Dots), false),
        (ROOT, "c/%2509.%2509./d", None, false),
        (ROOT, "c/.%09./d", named('\t'), false),
        (ROOT, "c/x%5C..%5C../d", named('\\'), false),
        (ROOT, "c/$Time$/d", Some(Identifier), false),
        ("/home/demo/copie #1", "b/c/d", named('#'), true),
        ("/home/demo?/copie", "b/c/d", named('?'), true),
        ("/home/demo/copie & 1;", "b/c/d", named('&'), true),
        // « & » et « ; » de deux parties du chemin : un autre dossier convient.
        ("/home/demo/copie & 1", "b;c/d/e", named('&'), true),
        ("/home/%2e%2e/copie", "b/c/d", Some(Dots), true),
        (
            "/home/$RepresentationID$/copie",
            "b/c/d",
            Some(Identifier),
            true,
        ),
        ("/home/demo/; 100 % (é) : $1 & co|", "b/c/d", None, false),
        ("/home/demo/Tom & Jerry", "l'été (1)/c + d/e", None, false),
        ("/home/demo/R&D", "b/c/d", None, false),
        (ROOT, ".&./c/d", named('&'), false),
        (ROOT, "%26%2e%26%2e/c/d", named('&'), false),
        ("/home/demo/a/../copies", "b/c/d", None, false),
        (ROOT, "b/c/d", None, false),
        (ROOT, "b%20c/100%25/d:e", None, false),
    ] {
        let at = u(&format!("http://h.test/{dir}/m.mpd"));
        let rel = safe_rel(&at).unwrap();
        let from = format!("{root}, {dir}");
        if matches!(want, Some(Character('?' | '#' | '&'))) {
            let p = naive_escape_from(&text, root, rel.to_str().unwrap());
            assert!(p.is_some(), "l'oracle voit la sortie : {from}");
        }
        let want = want.map(|cause| (cause, destination));
        let cause = |r: Result<(), CopyError>| match r {
            Err(CopyError::Location {
                cause, destination, ..
            }) => Some((cause, destination)),
            Err(e) => panic!("{from} : {e:?}"),
            Ok(()) => None,
        };
        let secret = at.join("../../../secret.mp4").unwrap();
        let planned = safe_rel(&secret).unwrap();
        let rels = [planned.to_str().unwrap()];
        let c = confine_under(root, &text, rel.to_str().unwrap(), &rels, &[]);
        if let Ok(c) = &c {
            assert_eq!(c.text, None, "texte du plan gardé : {from}");
            let out = c.text.as_deref().unwrap_or(&text);
            let p = naive_escape_from(out, root, rel.to_str().unwrap());
            assert_eq!(p, None, "{from}");
        }
        assert_eq!(cause(c.map(|_| ())), want, "contrôle : {from}");
        let known = check_mpd_location(&rel, Path::new(root));
        assert_eq!(cause(known), want, "avant tout téléchargement : {from}");
        // Dès le plan, pour ce qui vient de l'adresse.
        let r = rewrite_mpd(&text, at.as_str(), Some(&[secret.as_str()])).map(|_| ());
        assert_eq!(cause(r), want.filter(|(_, dest)| !dest), "plan : {from}");
    }
    // « \ » dans le nom même du MPD : un dossier pour certains.
    let stored = |n: &str| check_mpd_location(Path::new(n), Path::new(ROOT));
    assert!(matches!(
        stored("h.test/a/x\\..\\..\\m.mpd"),
        Err(CopyError::Location {
            cause: Character('\\'),
            ..
        })
    ));
    assert!(stored("h.test/a/m?x#&y;.mpd").is_ok());
    // « & » du serveur dans un dossier ordinaire : aucune sortie, mais refusé comme les autres.
    let served = check_mpd_location(
        Path::new("h.test/c & d/m.mpd"),
        Path::new("/home/demo/Tom & Jerry"),
    );
    assert!(matches!(
        served,
        Err(CopyError::Location {
            cause: Character('&'),
            destination: false,
            ..
        })
    ));
    assert!(stored("h.test/../m.mpd").is_err());
}

/// « : » dans le premier composant d'un relatif : lu comme un schéma, toujours écrit après « ./ ».
#[ma_trace::covers("NET.DL.03")]
#[test]
fn colon_never_reads_as_a_scheme() {
    for name in ["1:a/i.mp4", "é:i.mp4"] {
        let list = format!("<SegmentList><SegmentURL media=\"{name}\"/></SegmentList>");
        let text = mpd_with("", "", "", &list, "");
        let url = u("http://h.test/a/").join(name).unwrap();
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&[url.as_str()])).unwrap();
        let out = r.text.unwrap();
        assert!(out.contains("media=\"./"), "{out}");
        let rel = safe_rel(&url).unwrap();
        let rels = [rel.to_str().unwrap()];
        assert!(
            confine_mpd(&out, "h.test/a/m.mpd", &rels, &[])
                .text
                .is_none()
        );
        assert!(
            confine_mpd(&text, "h.test/a/m.mpd", &rels, &[])
                .text
                .is_some()
        );
    }
}

/// Adresse distante à `%xx` qui n'est pas de l'UTF-8 : gardée ; un « .. » encodé, jamais.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn remote_non_utf8_escape_kept() {
    let run = |v: &str| {
        let xml = format!("<Location>{v}</Location>");
        let text = mpd_with(&xml, "", "", "", "");
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&[])).unwrap();
        let out = r.text.unwrap_or_else(|| text.clone());
        let c = confine_mpd(&text, "h.test/a/m.mpd", &[], &[]);
        (out == text, c.text.is_none())
    };
    assert_eq!(run("https://l.test/w?a=%E9&amp;b=%FF/%E9"), (true, true));
    assert_eq!(run("https://l.test/w?a=/%2e%2E/"), (false, false));
}

/// Valeur absente, lue vide par certains : `.$RepresentationID$.` devient « .. ».
#[ma_trace::covers("NET.DL.03")]
#[test]
fn empty_value_never_makes_a_climb() {
    let rel = "h.test/a/m.mpd";
    for name in ["$RepresentationID$", "$Bandwidth$", "$Number$"] {
        let media = format!("{}secret.mp4", format!(".{name}./").repeat(4));
        let set = format!("<SegmentTemplate media=\"{media}\"/>");
        let text = mpd_with("", "", &set, "", "");
        let c = confine_mpd(
            &text,
            rel,
            &["h.test/a/.v0./.v0./.v0./.v0./secret.mp4"],
            &[],
        );
        assert!(c.text.is_some_and(|t| t.contains(REFUSED_URI)), "{name}");
        let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", None).unwrap();
        assert!(r.text.is_some_and(|t| t.contains(REFUSED_URI)), "{name}");
    }
}

/// Dossier à « ? » ou « # » encodé dans un texte relatif : un lecteur qui le décode y coupe sa
/// base, il ne compte donc pas dans la profondeur.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn encoded_cut_gives_no_depth() {
    for (v, climb, end) in [
        ("x%3Fy/c/d/", 0, 0),
        ("x%23y/../i.mp4", 1, -1),
        ("b/x%3fy/c/", 0, 1),
        ("b/i%3F.mp4", 0, 1),
        ("b/c/", 0, 2),
    ] {
        let s = super::Steps::of(v).unwrap();
        assert_eq!((s.climb, s.end), (climb, end), "{v}");
    }
}

/// `BaseURL` relative que `FFmpeg` relit comme du XML : « &…; » y disparaît, avec les dossiers qu'on
/// y comptait.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn entity_in_a_baseurl_stays_inside() {
    let rel = "h.test/a/b/m.mpd";
    let at = "http://h.test/a/b/m.mpd";
    let secret = "http://h.test/secret.mp4";
    let run = |base: &str, media: &str| {
        let list = format!("<SegmentList><SegmentURL media=\"{media}\"/></SegmentList>");
        let text = mpd_with(&format!("<BaseURL>{base}</BaseURL>"), "", "", &list, "");
        let c = confine_mpd(&text, rel, &["h.test/secret.mp4"], &[]).text;
        let r = rewrite_mpd(&text, at, Some(&[secret])).unwrap().text;
        (text, [c, r])
    };
    let mut escapes: Vec<String> = Vec::new();
    for base in [
        "../&amp;y;/z/",
        "../x&amp;y;/z/",
        "../x&amp;y/z;/",
        "../&#38;y;/z/",
        "../<![CDATA[&y;]]>/z/",
        "../&amp;y;&amp;x;/z/",
    ] {
        let (text, copies) = run(base, "../../../secret.mp4");
        assert!(naive_escape(&text, rel).is_some(), "l'oracle voit {base}");
        for c in copies {
            let p = naive_escape(c.as_deref().unwrap_or(&text), rel);
            escapes.extend(p.map(|p| format!("{base} : {p}")));
        }
    }
    assert_eq!(escapes, Vec::<String>::new());
    // Lu décodé, puis relu : il ne compte pas dans la profondeur.
    assert_eq!(super::Steps::of("x%26y%3B/c/").unwrap().end, 0);
    // « & » seul : hors de la liste admise pour ce que le serveur écrit.
    assert_eq!(super::place::ambiguous("a;b & c/d"), Some('&'));
    assert!(super::Steps::of("b/Tom & Jerry/c/").is_none());
}

/// Noms ordinaires, dans une URI et dans l'emplacement : gardés.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn ordinary_names_are_kept() {
    let plain = Path::new("h.test/Un été (1)/m.mpd");
    check_mpd_location(plain, Path::new("/home/demo/Tom & Jerry (R&D) [v2]")).unwrap();
    for name in [
        "Un été à Noël",
        "L'an 2 (suite) [v1.2]",
        "e\u{301}te\u{301}",
        "Tom et Jerry",
        "100 % réel, + de 5 € = 1/2 ~ fin!",
        "日本語・한국어",
        "a@b;c=d,e_f",
    ] {
        let list = format!("<SegmentList><SegmentURL media=\"{name}/i.mp4\"/></SegmentList>");
        let text = mpd_with(&format!("<BaseURL>{name}/</BaseURL>"), "", "", &list, "");
        let raw = name.replace("&amp;", "&");
        let at = u("http://h.test/").join(&format!("{}/m.mpd", raw.replace('%', "%25")));
        let at = at.unwrap();
        // Le texte porte un « % » nu : lu tel quel par l'URL comme par le disque.
        let url = at.join(&format!("{raw}/{raw}/i.mp4")).unwrap();
        let r = rewrite_mpd(&text, at.as_str(), Some(&[url.as_str()])).unwrap();
        assert_eq!((r.text, r.refused), (None, Vec::new()), "{name}");
        let manifest = safe_rel(&at).unwrap();
        check_mpd_location(&manifest, &Path::new("/home/demo").join(&raw)).unwrap();
        let rel = safe_rel(&url).unwrap();
        let c = confine_mpd(
            &text,
            manifest.to_str().unwrap(),
            &[rel.to_str().unwrap()],
            &[],
        );
        assert_eq!(c.text, None, "{name}");
    }
}

// --- Tour 4 : « & » seul, destination résolue, blancs devant une adresse, tirage au hasard ---

/// « & » sans « ; » : une libxml2 récente le retire seul du texte que `FFmpeg` réécrit. `.&.` se
/// lit alors « .. », et `&/x/` un chemin absolu (les quatre formes de la relecture 3, et des
/// voisines).
#[ma_trace::covers("NET.DL.03")]
#[test]
fn lone_ampersand_stays_inside() {
    let secret = "http://h.test/secret.mp4";
    let list = |m: &str| format!("<SegmentList><SegmentURL media=\"{m}\"/></SegmentList>");
    let base = |v: &str| format!("<BaseURL>{v}</BaseURL>");
    let mut escapes: Vec<String> = Vec::new();
    let mut seen = 0;
    for (at, v, media) in [
        ("http://h.test/m.mpd", "&amp;/hors/prive/", "v.mp4"),
        ("http://h.test/m.mpd", ".&amp;./", "../secret.mp4"),
        ("http://h.test/a/m.mpd", "../.&amp;./", "../secret.mp4"),
        (
            "http://h.test/a/m.mpd",
            "&amp;.&amp;./&amp;../",
            "../secret.mp4",
        ),
        (
            "http://h.test/a/m.mpd",
            "<![CDATA[.&.]]>/x/",
            "../../../secret.mp4",
        ),
        (
            "http://h.test/a/m.mpd",
            "x/&amp;/",
            "../../../../secret.mp4",
        ),
        ("http://h.test/a/m.mpd", "&amp;&amp;/", "../../secret.mp4"),
        ("http://h.test/a/m.mpd", "&#38;/hors/", "v.mp4"),
    ] {
        let rel = safe_rel(&u(at)).unwrap();
        let rel = rel.to_str().unwrap();
        for level in 0..4 {
            let b = base(v);
            let at_level = |n: usize| if n == level { b.as_str() } else { "" };
            let rep = format!("{}{}", at_level(3), list(media));
            let text = mpd_with(at_level(0), at_level(1), at_level(2), &rep, "");
            seen += usize::from(naive_escape(&text, rel).is_some());
            let c = confine_mpd(&text, rel, &["h.test/secret.mp4"], &[]).text;
            let r = rewrite_mpd(&text, at, Some(&[secret])).unwrap().text;
            for (how, copy) in [("contrôle", c), ("réécriture", r)] {
                let p = naive_escape(copy.as_deref().unwrap_or(&text), rel);
                escapes.extend(p.map(|p| format!("{v} (niveau {level}, {how}) : {p}")));
            }
        }
    }
    assert_eq!(seen, 32, "l'oracle voit chaque sortie");
    assert_eq!(escapes, Vec::<String>::new());
    // Dans l'adresse du MPD : refusée, et l'oracle voit pourquoi.
    let text = mpd_with("", "", "", &list("../secret.mp4"), "");
    assert!(naive_escape(&text, "h.test/.&./m.mpd").is_some());
    // Rien de ce que le serveur écrit ne garde un « & », encodé ou non.
    for v in ["Tom & Jerry/", "R&D/x/", "a&b", "x/&", "&"] {
        assert!(super::Steps::of(v).is_none(), "{v}");
    }
    assert_eq!(super::Steps::of("x%26y/c/").unwrap().end, 0);
}

/// Un « & » du serveur n'est jamais gardé dans un texte local, quelle que soit la forme écrite ;
/// la ressource reste lisible à distance, sans refus.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn served_ampersand_goes_remote() {
    let at = "http://h.test/a/m.mpd";
    for (v, media, url) in [
        ("R&amp;D/", "i.mp4", "http://h.test/a/R&D/i.mp4"),
        (
            "",
            "Tom &amp; Jerry.mp4",
            "http://h.test/a/Tom%20&%20Jerry.mp4",
        ),
        ("x/", "a&amp;b/i.mp4", "http://h.test/a/x/a&b/i.mp4"),
    ] {
        let list = format!("<SegmentList><SegmentURL media=\"{media}\"/></SegmentList>");
        let base = if v.is_empty() {
            String::new()
        } else {
            format!("<BaseURL>{v}</BaseURL>")
        };
        let text = mpd_with(&base, "", "", &list, "");
        let r = rewrite_mpd(&text, at, Some(&[url])).unwrap();
        assert_eq!(r.refused, Vec::new(), "{v}{media}");
        let out = r
            .text
            .unwrap_or_else(|| panic!("gardé tel quel : {v}{media}"));
        let read = designated(&out, &u("file:///home/demo/copie/h.test/a/m.mpd"));
        assert_eq!(read, vec![u(url)], "{out}");
        assert_naive_inside(&out, "h.test/a/m.mpd", v);
        let rel = safe_rel(&u(url)).unwrap();
        let c = confine_mpd(&out, "h.test/a/m.mpd", &[rel.to_str().unwrap()], &[]);
        assert_eq!((c.text, c.refused), (None, Vec::new()), "{out}");
    }
}

/// Destination à « & » : admise (« Tom & Jerry », `R&D`), sauf si un dossier, ses « & » retirés,
/// est vide, « . » ou « .. », ou si le chemin nomme alors un identifiant.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn destination_ampersand_judged_by_what_is_left() {
    use LocationCause::{Character, Identifier};
    let rel = Path::new("h.test/a/m.mpd");
    for (root, want) in [
        ("/home/demo/Tom & Jerry", None),
        ("/home/demo/R&D/copies", None),
        ("/home/demo/&co/a&", None),
        ("/home/demo/...&", None),
        ("/home/demo/&", Some(Character('&'))),
        ("/home/demo/&&&/copie", Some(Character('&'))),
        ("/home/demo/.&./copie", Some(Character('&'))),
        ("/home/demo/&.", Some(Character('&'))),
        ("/home/demo/&.&.&", Some(Character('&'))),
        ("/home/demo/$Num&ber$/copie", Some(Identifier)),
        ("/home/demo/$&RepresentationID&$", Some(Identifier)),
    ] {
        let got = match check_mpd_location(rel, Path::new(root)) {
            Ok(()) => None,
            Err(CopyError::Location {
                cause, destination, ..
            }) => {
                assert!(destination, "{root}");
                Some(cause)
            }
            Err(e) => panic!("{root} : {e:?}"),
        };
        assert_eq!(got, want, "{root}");
        let text = mpd_with("", "", "", "<SegmentBase/>", "");
        let c = confine_under(root, &text, "h.test/a/m.mpd", &[], &[]);
        assert_eq!(c.is_err(), want.is_some(), "contrôle : {root}");
    }
}

/// Adresse absolue précédée d'un blanc (U+2028, espace, fin de ligne) : `FFmpeg` n'y voit pas
/// `http` et ouvre le texte comme un fichier du dossier courant. Elle est écrite sans ce blanc.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn leading_blank_never_hides_an_address() {
    let rel = "h.test/a/m.mpd";
    let list = |m: &str| format!("<SegmentList><SegmentURL media=\"{m}\"/></SegmentList>");
    for blank in ["\u{2028}", "\u{a0}", " ", "\n  ", "&#x2028;", "\u{3000}\t"] {
        for (base, media) in [
            (format!("{blank}http://o.test/x/"), "i.mp4".to_owned()),
            (String::new(), format!("{blank}http://o.test/x/i.mp4")),
            (format!("{blank}https://o.test/x/ "), "../i.mp4".to_owned()),
        ] {
            let base = if base.is_empty() {
                base
            } else {
                format!("<BaseURL>{base}</BaseURL>")
            };
            let text = mpd_with(&base, "", "", &list(&media), "");
            assert!(naive_escape(&text, rel).is_some(), "l'oracle : {text}");
            let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&[])).unwrap();
            let out = r.text.unwrap_or_else(|| text.clone());
            assert_eq!(naive_escape(&out, rel), None, "{out}");
            assert_eq!(r.refused, Vec::new(), "{out}");
            assert!(out.contains("://o.test/x/"), "{out}");
            // Le contrôle seul la refuse ; écrite sans blanc, il la garde.
            let c = confine_mpd(&text, rel, &[], &[]);
            assert!(c.text.is_some_and(|t| t.contains(REFUSED_URI)), "{text}");
            assert_eq!(confine_mpd(&out, rel, &[], &[]).text, None, "{out}");
        }
    }
    // Sans blanc devant : gardée telle quelle, blancs de fin compris.
    let text = mpd_with(
        "<BaseURL>http://o.test/x/ \n</BaseURL>",
        "",
        "",
        &list("i.mp4"),
        "",
    );
    let r = rewrite_mpd(&text, "http://h.test/a/m.mpd", Some(&[])).unwrap();
    assert_eq!(r.text, None);
}

/// Destination résolue une fois : un lien suivi de « .. » se lit alors partout comme le noyau le
/// lit, et c'est le chemin résolu qui est jugé.
#[cfg(unix)]
#[ma_trace::covers("NET.DL.03")]
#[test]
fn destination_resolved_once() {
    let tmp = tempfile::tempdir().unwrap();
    let real = std::fs::canonicalize(tmp.path()).unwrap();
    std::fs::create_dir_all(real.join("a/b")).unwrap();
    std::fs::create_dir_all(real.join("x & y;")).unwrap();
    std::os::unix::fs::symlink(real.join("a/b"), real.join("lien")).unwrap();
    std::os::unix::fs::symlink(real.join("x & y;"), real.join("simple")).unwrap();
    let resolved = |p: &str| resolve_destination(&real.join(p)).unwrap();
    assert_eq!(resolved("lien/../copies"), real.join("a/copies"));
    assert_eq!(resolved("lien"), real.join("a/b"));
    assert_eq!(resolved("a/./b/../neuf/sous/../x"), real.join("a/neuf/x"));
    assert_eq!(resolved("absent/../.."), real.parent().unwrap());
    assert_eq!(resolved("lien/neuf/../.."), real.join("a"));
    let manifest = Path::new("h.test/a/m.mpd");
    check_mpd_location(manifest, &real.join("lien/../copies")).unwrap();
    assert!(matches!(
        check_mpd_location(manifest, &real.join("simple/copies")),
        Err(CopyError::Location {
            cause: LocationCause::Character('&'),
            destination: true,
            ..
        })
    ));
}

/// Tirage sans dépendance (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap()
    }

    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
}

/// Morceaux d'une valeur hostile ; ceux de `RAW` sont écrits tels quels dans le XML.
const PLAIN: &[&str] = &[
    "m.mpd.orig",
    ".orig",
    ".part",
    "a",
    "b",
    "v0",
    "i.mp4",
    "s.m4s",
    "/",
    "/",
    "/",
    "/",
    "..",
    "..",
    "..",
    ".",
    "&",
    "&",
    "&",
    ";",
    "%2e",
    "%2E%2e",
    "%2F",
    "%26",
    "%3B",
    "%3F",
    "%23",
    "?",
    "#",
    "\\",
    ":",
    "$",
    "$$",
    "$RepresentationID$",
    "$Number$",
    "$Bandwidth$",
    "$Time$",
    "$Number%05d$",
    " ",
    "\u{2028}",
    "\u{a0}",
    "\t",
    "\n",
    "http://h.test/",
    "http://o.test/x/",
    "https://o.test/",
    "HTTP://o.test/",
    "file:",
    "file:///",
    "é",
    "Tom & Jerry",
    "R&D",
    "'",
    "%",
    "=",
    "x:",
];
const RAW: &[&str] = &[
    "&y;",
    "&#46;",
    "&#x2e;",
    "&#38;",
    "&#x2028;",
    "&;",
    "&amp;amp;",
];
const RAW_TEXT: &[&str] = &["<![CDATA[.&.]]>", "<![CDATA[&]]>", "<!--c-->"];
const DIRS: &[&str] = &[
    "a",
    "b",
    "c",
    "x y",
    "é",
    ".&.",
    "&",
    "x&y",
    "a;b",
    "R&D",
    "%2e%2e",
    "%26",
    "x%3Fy",
    "$Number$",
    "$$",
    "Tom & Jerry",
    "..&",
    "&.",
    "a&b;c",
    "x:y",
    "(1) [v2]",
    "100%25",
];
const DESTS: &[&str] = &[
    "copie",
    "copie",
    "copie",
    "Tom & Jerry",
    "R&D",
    "&",
    ".&.",
    "&.",
    "a&",
    "x;y",
    "$$",
    "$Num&ber$",
    "a b",
    "é",
    "..&",
    "&..",
    "l'été (1) [v2]",
    "100 %",
    "a:b",
    "&&",
    "a&&b",
];
const IDS: &[&str] = &[
    "orig",
    ".orig",
    "v0",
    "v1",
    "1",
    "..",
    ".",
    "a/b",
    "",
    "$Number$",
    "x&amp;y",
    "&amp;",
    "Bandwidth",
    "$",
];

/// Valeur hostile, écrite pour un texte (`text`) ou un attribut entre guillemets.
fn hostile_value(rng: &mut Rng, text: bool) -> String {
    let mut out = String::new();
    for _ in 0..=rng.below(5) {
        match rng.below(12) {
            0 => out.push_str(rng.pick(RAW)),
            1 if text => out.push_str(rng.pick(RAW_TEXT)),
            _ => {
                let t = rng.pick(PLAIN);
                out.push_str(&t.replace('&', "&amp;").replace('"', "&quot;"));
            }
        }
    }
    out
}

/// MPD au hasard : `BaseURL` à deux niveaux au plus, modèle ou liste, identifiants hostiles.
fn random_mpd(rng: &mut Rng) -> String {
    let mut bases = [String::new(), String::new(), String::new(), String::new()];
    for _ in 0..rng.below(3) {
        let v = hostile_value(rng, true);
        bases[rng.below(4)] = format!("<BaseURL>{v}</BaseURL>");
    }
    let [mpd, period, set, rep] = bases;
    let (media, init) = (hostile_value(rng, false), hostile_value(rng, false));
    let template =
        format!("<SegmentTemplate duration=\"2\" initialization=\"{init}\" media=\"{media}\"/>");
    let list = format!(
        "<SegmentList><Initialization sourceURL=\"{init}\"/><SegmentURL media=\"{media}\"/></SegmentList>"
    );
    let (set, v0, v1) = match rng.below(3) {
        0 => (format!("{set}{template}"), rep, String::new()),
        1 => (set, format!("{rep}{list}"), template),
        _ => (set, format!("{rep}{list}"), "<SegmentBase/>".to_owned()),
    };
    let text = mpd_with(&mpd, &period, &set, &v0, &v1);
    let text = text.replace("id=\"v0\"", &format!("id=\"{}\"", rng.pick(IDS)));
    if rng.below(4) == 0 {
        text.replace("bandwidth=\"200\"", "bandwidth=\"../..\"")
    } else {
        text
    }
}

/// Contrôle différentiel au hasard : adresses, destinations, `BaseURL`, identifiants et modèles
/// tirés d'un alphabet hostile, passés par le contrôle d'emplacement, la réécriture et le contrôle
/// final réels ; le lecteur naïf (les deux libxml2 comprises) ne sort jamais d'une copie admise.
/// `MA_MPD_RANDOM_SECS` : durée du tirage (à défaut, 300 tirages d'une graine fixe) ;
/// `MA_MPD_RANDOM_SEED` : graine.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn random_copies_stay_inside() {
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let secs = env("MA_MPD_RANDOM_SECS");
    let seed = env("MA_MPD_RANDOM_SEED").unwrap_or(0x17A_2026);
    let mut rng = Rng(seed | 1);
    let start = std::time::Instant::now();
    let (mut drawn, mut refused, mut unread, mut admitted, mut local) = (0, 0, 0, 0, 0);
    while secs.map_or(drawn < 300, |s| start.elapsed().as_secs() < s) {
        drawn += 1;
        let dirs: Vec<&str> = (0..rng.below(4)).map(|_| rng.pick(DIRS)).collect();
        let at = format!("http://h.test/{}/m.mpd", dirs.join("/")).replace("//m.mpd", "/m.mpd");
        let root = format!("/home/demo/{}", rng.pick(DESTS));
        let root = if rng.below(4) == 0 {
            format!("{root}/{}", rng.pick(DESTS))
        } else {
            root
        };
        let text = random_mpd(&mut rng);
        let from = format!("graine {seed}, tirage {drawn} : {at} sous {root}\n{text}");
        let Some(rel) = Url::parse(&at).ok().and_then(|a| safe_rel(&a)) else {
            unread += 1;
            continue;
        };
        let rel = rel.to_str().unwrap();
        let at = u(&at);
        let Ok((model, _)) = ma_dash::parse(text.as_bytes(), &at) else {
            unread += 1;
            continue;
        };
        drop(model);
        let mut urls: Vec<String> = designated(&text, &at)
            .into_iter()
            .filter(|d| web(d) && safe_rel(d).is_some())
            .map(|d| d.to_string())
            .collect();
        urls.sort();
        urls.dedup();
        let rels: Vec<PathBuf> = urls.iter().map(|x| safe_rel(&u(x)).unwrap()).collect();
        let rels: Vec<&str> = rels.iter().map(|r| r.to_str().unwrap()).collect();
        let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
        let placed = check_mpd_location(Path::new(rel), Path::new(&root));
        let inside = |text: &str, how: &str| {
            let p = naive_escape_from(text, &root, rel);
            assert_eq!(p, None, "{how}, {from}\n{text}");
        };
        // Le contrôle seul, sur le texte du serveur.
        let alone = confine_under(&root, &text, rel, &rels, &[]);
        if placed.is_err() {
            assert!(matches!(placed, Err(CopyError::Location { .. })), "{from}");
            assert!(matches!(alone, Err(CopyError::Location { .. })), "{from}");
            refused += 1;
            continue;
        }
        let Ok(alone) = alone else {
            unread += 1;
            continue;
        };
        inside(alone.text.as_deref().unwrap_or(&text), "contrôle seul");
        // La copie : réécriture, puis contrôle.
        let Ok(r) = rewrite_mpd(&text, at.as_str(), Some(&urls)) else {
            unread += 1;
            continue;
        };
        let out = r.text.unwrap_or_else(|| text.clone());
        let c =
            confine_under(&root, &out, rel, &rels, &[]).unwrap_or_else(|e| panic!("{e:?}, {from}"));
        let out = c.text.unwrap_or(out);
        inside(&out, "copie");
        let again = confine_under(&root, &out, rel, &rels, &[]).unwrap();
        assert_eq!(again.text, None, "point fixe, {from}\n{out}");
        admitted += 1;
        let read = designated(
            &out,
            &Url::from_file_path(Path::new(&root).join(rel)).unwrap(),
        );
        local += usize::from(read.iter().any(|d| d.scheme() == "file"));
        if let Some(dir) = std::env::var_os("MA_MPD_RANDOM_DUMP") {
            let at = PathBuf::from(dir).join(format!("{drawn}"));
            let file = at.join(root.trim_start_matches('/')).join(rel);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, &out).unwrap();
            std::fs::write(at.join("racine"), &root).unwrap();
        }
    }
    eprintln!(
        "{drawn} tirages : {refused} emplacements refusés, {unread} illisibles, {admitted} copies admises dont {local} lues en local"
    );
    if secs.is_none() {
        assert!(
            admitted > 50 && refused > 20 && local > 10,
            "{admitted}, {refused}, {local}"
        );
    }
}

/// Jetons signés dans la requête d'un segment (« & », « ; », « = », « ~ ») : la ressource reste
/// copiée, sous un nom local sans « & », et rien n'est refusé.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn signed_queries_stay_local() {
    let at = "http://h.test/a/m.mpd";
    for query in [
        "Policy=eyJ9&amp;Signature=a~b-c_&amp;Key-Pair-Id=K1",
        "hdnts=st=1~exp=2~acl=/*~hmac=ab",
        "a=1&amp;b=2;c=3",
        "token=x%26y",
    ] {
        let media = format!("v/i.mp4?{query}");
        let list = format!("<SegmentList><SegmentURL media=\"{media}\"/></SegmentList>");
        let text = mpd_with("<BaseURL>Un été (1)/</BaseURL>", "", "", &list, "");
        let url = u(at)
            .join("Un été (1)/")
            .unwrap()
            .join(&media.replace("&amp;", "&"))
            .unwrap();
        let rel = safe_rel(&url).unwrap();
        let rel = rel.to_str().unwrap();
        assert!(!rel.contains('&'), "{rel}");
        let r = rewrite_mpd(&text, at, Some(&[url.as_str()])).unwrap();
        assert_eq!(r.refused, Vec::new(), "{query}");
        let out = r.text.unwrap();
        let c = confine_mpd(&out, "h.test/a/m.mpd", &[rel], &[]);
        assert_eq!((c.text, c.refused), (None, Vec::new()), "{out}");
        let local = Url::from_file_path(Path::new(ROOT).join("h.test/a/m.mpd")).unwrap();
        let want = Url::from_file_path(Path::new(ROOT).join(rel)).unwrap();
        assert_eq!(designated(&out, &local), vec![want], "{out}");
        assert_naive_inside(&out, "h.test/a/m.mpd", query);
    }
}
