//! Essais du MPD réécrit en noms fabriqués (`COPY.PLAY.01`).

use super::super::localize::{Localized, RepFate, Uncopiable, localize, pattern};
use super::*;
use crate::ott::copy::names::{Group, LocalName, Media, Names, Role};
use ma_dash::{AddressingKind, ContentKind, Mpd, RepRef, SegmentIter, Segmenter};
use ma_trace::covers;

const AT: &str = "http://h.test/a/b/manifest.mpd";

fn read(text: &str, at: &Url) -> Mpd {
    ma_dash::parse_str(text.trim_start_matches('\u{feff}'), at)
        .unwrap()
        .0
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

/// Copie telle que le plan la prépare : dossiers de tous les modèles, puis noms des ressources des
/// Representations choisies.
struct Plan {
    at: Url,
    model: Mpd,
    fates: HashMap<RepRef, RepFate>,
    names: Names,
    folders: HashMap<RepRef, String>,
    /// Nom de chaque ressource : init, puis segments ou fichier entier.
    planned: HashMap<RepRef, (Option<LocalName>, Vec<LocalName>)>,
}

fn plan(text: &str, at: &str, chosen: &dyn Fn(RepRef) -> bool) -> Plan {
    let at = u(at);
    let model = read(text, &at);
    let mut p = Plan {
        fates: HashMap::new(),
        names: Names::new(),
        folders: HashMap::new(),
        planned: HashMap::new(),
        at,
        model,
    };
    let mut by_key: HashMap<String, String> = HashMap::new();
    let mut sg = Segmenter::new(&p.model, &p.at);
    for r in refs(&p.model) {
        let set = &p.model.periods[r.period as usize].adaptation_sets[r.set as usize];
        let group = match set.kind {
            ContentKind::Audio => Group::Audio,
            ContentKind::Text => Group::Text,
            ContentKind::Image => Group::Image,
            _ => Group::Video,
        };
        let key = pattern(&p.model, &p.at, r).unwrap_or_else(|| format!("{r:?}"));
        let folder = by_key
            .entry(key)
            .or_insert_with(|| p.names.folder(group, 1))
            .clone();
        p.folders.insert(r, folder.clone());
        if !chosen(r) {
            continue;
        }
        let rep = &set.representations[r.rep as usize];
        let media = Media::of_mime(rep.mime_type.as_deref(), rep.codecs.as_deref());
        let named = sg
            .segments(r)
            .ok()
            .filter(|s| s.init().is_some() || !has_init(&p.model, r))
            .and_then(|s| named(&mut p.names, &s, &folder, media));
        let fate = match named {
            Some(v) => {
                p.planned.insert(r, v);
                RepFate::Local { folder, media }
            }
            None => RepFate::Refused,
        };
        p.fates.insert(r, fate);
    }
    p
}

/// Vrai si une déclaration de `r` annonce un init, calculable ou non.
fn has_init(model: &Mpd, at: RepRef) -> bool {
    let period = &model.periods[at.period as usize];
    let set = &period.adaptation_sets[at.set as usize];
    let own = &set.representations[at.rep as usize].segment_info;
    [&period.segment_info, &set.segment_info, own]
        .iter()
        .any(|d| {
            let template = d.template.as_ref();
            template.is_some_and(|t| t.initialization.is_some() || t.init_element.is_some())
        })
}

/// Noms des ressources de `segs` ; `None` si l'une n'est pas du web, est incalculable ou n'a pas le nom
/// du modèle.
fn named(
    names: &mut Names,
    segs: &SegmentIter,
    folder: &str,
    media: Media,
) -> Option<(Option<LocalName>, Vec<LocalName>)> {
    let init = match segs.init() {
        Some((url, _)) => {
            Some(names.name(folder, Role::Init, media, web(&url).then_some(&url)?)?)
        }
        None => None,
    };
    if segs.kind() == AddressingKind::Base {
        let url = segs.base_url();
        let whole = names.name(folder, Role::Whole, media, web(url).then_some(url)?)?;
        return Some((init, vec![whole]));
    }
    let template = segs.kind() != AddressingKind::List;
    let (numbered, timed) = (segs.uses_number(), segs.uses_time());
    let mut out = Vec::new();
    for s in segs.iter() {
        let role = match (s.number, s.time) {
            (Some(n), _) if template && numbered => Role::Numbered(n),
            (_, Some(t)) if template && timed => Role::Timed(t),
            _ if template || s.uri == *segs.base_url() => Role::Whole,
            _ => Role::Segment,
        };
        out.push(names.name(folder, role, media, web(&s.uri).then_some(&s.uri)?)?);
    }
    (out.len() as u64 == segs.len()).then_some((init, out))
}

fn run(p: &Plan, text: &str) -> Localized {
    let out = try_run(p, text, u64::MAX, false).unwrap();
    // Une adresse refusée se lit, et reste courte.
    for u in &out.refused {
        assert!(
            (u.as_str() != REFUSED_URI || text.contains(REFUSED_URI))
                && u.as_str().len() <= 4 << 10,
            "{u}\n{text}"
        );
    }
    out
}

fn try_run(p: &Plan, text: &str, room: u64, cancel: bool) -> Result<Localized, CopyError> {
    let mut room = room;
    let cancel = AtomicBool::new(cancel);
    localize(
        text, &p.model, &p.at, &p.fates, &p.names, &mut room, &cancel,
    )
}

const FAKE: &str = "http://copie.invalid/x/manifest.mpd";

/// Le MPD réécrit donne, pour chaque Representation copiée, segment par segment, le nom prévu et le
/// même instant.
fn assert_faithful(p: &Plan, out: &str, from: &str) {
    let fake = u(FAKE);
    let new = read(out, &fake);
    assert_eq!(refs(&new), refs(&p.model), "{from}\n{out}");
    let (mut a, mut b) = (Segmenter::new(&p.model, &p.at), Segmenter::new(&new, &fake));
    for (r, (init, segs)) in &p.planned {
        let ctx = format!("{from} : {r:?}\n{out}");
        let (old, new) = (a.segments(*r).unwrap(), b.segments(*r).unwrap());
        let local = |n: &LocalName| fake.join(n.as_str()).unwrap();
        assert_eq!(new.kind(), old.kind(), "{ctx}");
        assert_eq!(
            new.init(),
            init.as_ref()
                .map(|n| (local(n), old.init().and_then(|(_, r)| r))),
            "{ctx}"
        );
        if old.kind() == AddressingKind::Base {
            assert_eq!(*new.base_url(), local(&segs[0]), "{ctx}");
            assert_eq!(
                new.base().map(|b| (b.index_range, b.timescale)),
                old.base().map(|b| (b.index_range, b.timescale)),
                "{ctx}"
            );
            continue;
        }
        assert_eq!(new.len(), segs.len() as u64, "{ctx}");
        for ((x, y), name) in old.iter().zip(new.iter()).zip(segs) {
            assert_eq!(y.uri, local(name), "{ctx}");
            let when = |s: &ma_dash::SegmentRef| (s.number, s.time, s.start, s.duration, s.range);
            assert_eq!(when(&y), when(&x), "{ctx}");
        }
    }
}

/// Toute URI de `out` est fabriquée, absolue ou refusée, sans « .. » ; et VLC, qui ne
/// résout pas une adresse, reste dans la copie.
fn assert_no_server_text(p: &Plan, out: &str, from: &str) {
    let mut fabricated: HashSet<String> = ["./", "absent.bin"].map(str::to_owned).into();
    let mut dirs = HashSet::new();
    for f in p.folders.values() {
        dirs.insert(f.clone());
        fabricated.insert(format!("{f}/"));
        for ext in ["m4s", "mp4", "webm", "ts", "bin", "vtt"] {
            for stem in ["seg-$Number%05d$", "seg-$Time$"] {
                fabricated.insert(format!("{stem}.{ext}"));
                fabricated.insert(format!("{f}/{stem}.{ext}"));
            }
        }
    }
    for (init, segs) in p.planned.values() {
        for n in init.iter().chain(segs) {
            let n = n.as_str();
            fabricated.insert(n.to_owned());
            fabricated.extend(n.rsplit('/').next().map(str::to_owned));
        }
    }
    for uri in ma_dash::mpd_uris(out).unwrap() {
        let v = ma_dash::uri_value(&out[uri.range.clone()], uri.attr.is_some()).unwrap();
        assert!(
            fabricated.contains(&v)
                || v.starts_with("https://")
                || v.starts_with("http://")
                || v.starts_with(REFUSED_URI),
            "{v} : {from}\n{out}"
        );
    }
    for uri in ma_dash::mpd_uris(out).unwrap() {
        let v = &out[uri.range];
        assert!(
            v.split(['/', '\\']).all(|p| p != ".."),
            "{v} : {from}\n{out}"
        );
    }
    for f in naive::vlc(out, &format!("{ROOT}/manifest.mpd")) {
        assert!(
            format!("{f}/").starts_with(&format!("{ROOT}/")),
            "{f} : {from}\n{out}"
        );
    }
}

/// Ligne de chaque élément nommé, dans l'ordre.
fn element_lines(text: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for (i, line) in text.split('\n').enumerate() {
        for t in line.split('<').skip(1) {
            let name: String = t
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == ':')
                .collect();
            if !name.is_empty() {
                out.push((name, i + 1));
            }
        }
    }
    out
}

/// `new` a les éléments de `old`, chacun à sa ligne, et peut-être d'autres.
fn assert_same_lines(old: &str, new: &str) {
    let mut found = element_lines(new).into_iter();
    for e in element_lines(old) {
        assert!(found.any(|n| n == e), "{e:?}\n{new}");
    }
    assert_eq!(old.matches('\n').count(), new.matches('\n').count());
}

fn corpus() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for e in ma_testkit::all().iter().filter(|e| e.dash().is_some()) {
        let text = std::fs::read_to_string(ma_testkit::corpus_file(&e.name)).unwrap();
        out.push((e.name.clone(), text));
    }
    assert!(out.len() >= 11);
    out
}

/// Adressages rares, chacun lisible par le modèle.
#[allow(clippy::too_many_lines)] // une forme par entrée
fn forms() -> Vec<(&'static str, String)> {
    let list = "<SegmentList duration=\"2\" startNumber=\"4\">\n<Initialization sourceURL=\"i.mp4\"/>\n<SegmentURL media=\"x/1.m4s\"/>\n<SegmentURL media=\"x/2.m4s\" index=\"x/2.idx\"/>\n</SegmentList>";
    let b = |v: &str| format!("<BaseURL>{v}</BaseURL>");
    vec![
        ("modèle hérité", mpd_with("", "", NUMBERED, "", "")),
        ("modèle de la Period", mpd_with("", NUMBERED, "", "", "")),
        (
            "modèle propre qui surcharge",
            mpd_with(
                "",
                NUMBERED,
                "<SegmentTemplate media=\"b/$Bandwidth$-$Number$\"/>",
                "<SegmentTemplate startNumber=\"7\"/>",
                "<SegmentTemplate initialization=\"autre\"><RepresentationIndex sourceURL=\"r\"/></SegmentTemplate>",
            ),
        ),
        (
            "instants, S@r",
            mpd_with(
                &b("http://cdn.test/x/"),
                "",
                "<SegmentTemplate timescale=\"10\" media=\"$RepresentationID$-$Time$.m4s\" index=\"$Time$.idx\" bitstreamSwitching=\"bs\"><SegmentTimeline><S t=\"5\" d=\"7\" r=\"3\"/>\n<S d=\"9\" r=\"-1\"/></SegmentTimeline></SegmentTemplate>",
                &b("v0/"),
                "",
            ),
        ),
        (
            "sans variable",
            mpd_with(
                "",
                "",
                "<SegmentTemplate media=\"$RepresentationID$.mp4\"/>",
                "",
                "",
            ),
        ),
        (
            "init en élément",
            mpd_with(
                "",
                "",
                "<SegmentTemplate duration=\"2\" media=\"$RepresentationID$/$Number$\"><Initialization sourceURL=\"$RepresentationID$/i\"/></SegmentTemplate>",
                "",
                "",
            ),
        ),
        (
            "init à plage, hérité",
            mpd_with(
                "",
                "",
                "<SegmentTemplate duration=\"2\" media=\"$RepresentationID$/$Number$\"><Initialization sourceURL=\"i\" range=\"0-9\"/></SegmentTemplate>",
                "",
                "<SegmentTemplate startNumber=\"3\"/>",
            ),
        ),
        (
            "init à plage sans adresse",
            mpd_with(
                "",
                "",
                "<SegmentTemplate duration=\"2\" media=\"$RepresentationID$/$Number$\"><Initialization range=\"0-9\"/></SegmentTemplate>",
                &b("f0.mp4"),
                &b("f1.mp4"),
            ),
        ),
        ("liste propre", mpd_with("", "", "", list, list)),
        (
            "liste héritée, même rang",
            mpd_with("", "", list, &b("v0/"), &b("v1/")),
        ),
        (
            "liste héritée, noms différents",
            mpd_with(
                "",
                "",
                list,
                &b("v0/"),
                &format!("{}<SegmentList/>", b("v0/x/../")),
            ),
        ),
        (
            "liste de la Period, init de l'ensemble",
            mpd_with(
                "",
                list,
                "<SegmentList timescale=\"1\"><Initialization sourceURL=\"j.mp4\" range=\"1-4\"/></SegmentList>",
                &b("v0/"),
                "",
            ),
        ),
        (
            "liste de plages",
            mpd_with(
                "",
                "",
                "",
                &format!(
                    "{}<SegmentList><Initialization range=\"0-9\"/><SegmentURL mediaRange=\"10-19\"/><SegmentURL mediaRange=\"20-29\"/><SegmentURL media=\"fin.m4s\"/></SegmentList>",
                    b("f.mp4")
                ),
                "",
            ),
        ),
        (
            "SegmentBase",
            mpd_with(
                &b("/racine/"),
                "",
                "<SegmentBase indexRange=\"10-20\" timescale=\"5\"><Initialization range=\"0-9\"/><RepresentationIndex sourceURL=\"x.idx\"/></SegmentBase>",
                &b("f0.mp4"),
                &b("f1.mp4"),
            ),
        ),
        (
            "SegmentBase, init à part",
            mpd_with(
                "",
                "",
                "<SegmentBase indexRange=\"10-20\"><Initialization sourceURL=\"i.mp4\"/></SegmentBase>",
                &b("f0.mp4"),
                &format!("{}<SegmentBase timescale=\"9\"/>", b("f1.mp4")),
            ),
        ),
        (
            "BaseURL seule",
            mpd_with(
                &b("x/"),
                &b("y/"),
                "",
                &b("f0.mp4"),
                &format!("{}{}", b("f1.mp4"), b("http://autre.test/f1.mp4")),
            ),
        ),
    ]
}

const ALL: &dyn Fn(RepRef) -> bool = &|_| true;

/// Réécrit le MPD hostile `text`, chaque Representation choisie, puis une, puis aucune : la copie ne
/// garde rien du serveur, reste fidèle, et le lecteur naïf n'en sort pas.
pub(super) fn assert_mpd_stays_inside(text: &str, from: &str) {
    for chosen in [ALL, &|r| r.rep == 0, &|_| false] {
        let p = plan(text, AT, chosen);
        let out = run(&p, text);
        assert_no_server_text(&p, &out.text, from);
        assert_faithful(&p, &out.text, from);
        assert_naive_inside(&out.text, "manifest.mpd", from);
        assert_only_the_copy_remains(&p, &out.text, from);
    }
}

/// `text` réécrit, chaque Representation choisie.
pub(super) fn try_all(text: &str) -> Result<String, CopyError> {
    let p = plan(text, AT, ALL);
    try_run(&p, text, 256 << 20, false).map(|out| out.text)
}

#[covers("COPY.PLAY.01")]
#[test]
fn rewritten_mpd_designates_the_planned_files() {
    let mut all = corpus();
    for (name, text) in corpus() {
        let i = text.find("<Period").unwrap();
        for b in [
            "http://cdn.test/x/",
            "../c%20d/",
            "//cdn.test:8080/q.mpd?tok=1",
        ] {
            let moved = format!("{}<BaseURL>{b}</BaseURL>{}", &text[..i], &text[i..]);
            all.push((format!("{name}, {b}"), moved));
        }
    }
    all.extend(forms().into_iter().map(|(n, t)| (n.to_owned(), t)));
    for (name, text) in &all {
        for some in 0..4 {
            // Toutes, puis une sur deux, puis aucune.
            let p = plan(text, AT, &|r| match some {
                0 => true,
                1 => r.rep == 0,
                2 => r.rep != 0,
                _ => false,
            });
            let from = format!("{name}, choix {some}");
            assert!(some > 0 || !p.planned.is_empty(), "{from}");
            assert!(
                some > 0 || p.planned.len() == refs(&p.model).len(),
                "{from}"
            );
            let out = run(&p, text);
            assert_eq!(out.uncopiable, [], "{from}\n{}", out.text);
            assert_eq!(out.refused, [], "{from}\n{}", out.text);
            assert_faithful(&p, &out.text, &from);
            assert_no_server_text(&p, &out.text, &from);
            assert_same_lines(text, &out.text);
            assert_only_the_copy_remains(&p, &out.text, &from);
        }
    }
}

/// Réduit par [`ma_dash::offline_mpd`] : seules restent les Representations copiées, aux mêmes noms, et
/// aucune adresse de média du serveur.
fn assert_only_the_copy_remains(p: &Plan, out: &str, from: &str) {
    if p.planned.is_empty() {
        return;
    }
    let kept: HashSet<RepRef> = p.planned.keys().copied().collect();
    let now = ma_dash::DateTime { unix_ns: 0 };
    let cancel = AtomicBool::new(false);
    let out = ma_dash::offline_mpd(out, &kept, now, &cancel);
    let out = out.unwrap().unwrap().text;
    let fake = u(FAKE);
    let new = read(&out, &fake);
    let mut planned: Vec<_> = p.planned.iter().collect();
    planned.sort_by_key(|(r, _)| **r);
    assert_eq!(refs(&new).len(), planned.len(), "{from}\n{out}");
    let mut sg = Segmenter::new(&new, &fake);
    for (r, (_, (init, names))) in refs(&new).into_iter().zip(planned) {
        let segs = sg.segments(r).unwrap();
        let local = |n: &LocalName| fake.join(n.as_str()).unwrap();
        let ctx = format!("{from} : {r:?}\n{out}");
        assert_eq!(segs.init().map(|i| i.0), init.as_ref().map(local), "{ctx}");
        if segs.kind() == AddressingKind::Base {
            assert_eq!(*segs.base_url(), local(&names[0]), "{ctx}");
        } else if new.kind == p.model.kind {
            let is: Vec<Url> = segs.iter().map(|s| s.uri).collect();
            let want: Vec<Url> = names.iter().map(local).collect();
            assert_eq!(is, want, "{ctx}");
        }
    }
    for uri in ma_dash::mpd_uris(&out)
        .unwrap()
        .iter()
        .filter(|u| !u.remote)
    {
        let v = &out[uri.range.clone()];
        assert!(!v.starts_with("http"), "{v} : {from}\n{out}");
    }
    assert_no_server_text(p, &out, from);
    assert_naive_inside(&out, "manifest.mpd", from);
}

/// Les valeurs hostiles, à chaque place : aucun texte du serveur, et rien ne sort de la copie pour
/// un lecteur qui ne sait pas résoudre une adresse.
#[covers("COPY.PLAY.01")]
#[covers("COPY.NAME.01")]
#[test]
fn no_server_text_remains() {
    let base = |v: &str| format!("<BaseURL>{v}</BaseURL>");
    // Chaque valeur avec elle-même et deux autres.
    for (i, a) in HOSTILE.iter().enumerate() {
        for step in [0, 1, 7] {
            let b = HOSTILE[(i + step) % HOSTILE.len()];
            let set = format!(
                "<SegmentTemplate duration=\"2\" media=\"{b}\" initialization=\"{b}\" index=\"{a}\"/>"
            );
            let list = format!(
                "{}<SegmentList><Initialization sourceURL='{b}'/><SegmentURL media='{b}' index='{a}'/><SegmentURL/></SegmentList>",
                base(a)
            );
            let whole = format!("{}{}<SegmentBase/>", base(a), base(b));
            for text in [
                mpd_with(&base(a), &base(b), &set, "", &list),
                mpd_with("", "", &set, &whole, &base(b)),
                mpd_with(&base(a), "", &list, "", &base(b)),
            ] {
                for chosen in [ALL, &|r| r.rep == 0, &|_| false] {
                    let p = plan(&text, AT, chosen);
                    let from = format!("{a} | {b}\n{text}");
                    let out = run(&p, &text);
                    assert_no_server_text(&p, &out.text, &from);
                    assert_faithful(&p, &out.text, &from);
                    assert_naive_inside(&out.text, "manifest.mpd", &from);
                }
            }
        }
    }
}

#[covers("COPY.PLAY.01")]
#[test]
fn element_lines_unchanged() {
    let text = format!(
        "\u{feff}<?xml version=\"1.0\"\nencoding=\"utf-8\"?>\n<!-- un\ndeux -->\n{}",
        mpd_with(
            "<BaseURL\n>\n<!--\n-->http://h.test/z/\n</BaseURL\n>\n<Location>\nl.mpd\n</Location>",
            "<BaseURL><![CDATA[\nq/]]></BaseURL>",
            "<SegmentList\nduration=\"2\">\n<SegmentURL\nmedia=\"a\nb\"/>\n<SegmentURL media=\"c\"/></SegmentList>",
            "\n<BaseURL>v0/</BaseURL>\n",
            "\n",
        )
    );
    for chosen in [ALL, &|r| r.rep == 0, &|r| r.rep == 1] {
        let p = plan(&text, AT, chosen);
        let out = run(&p, &text);
        assert_same_lines(&text, &out.text);
        assert_faithful(&p, &out.text, "lignes");
    }
}

/// Texte de plusieurs lignes, hors de toute URI, refusé en entier parce qu'il se lit `file:` : ses sauts de ligne
/// restent, et les éléments qui le suivent gardent leur ligne (cible de fuzzing `copy_rewrite`).
#[covers("COPY.PLAY.01")]
#[test]
fn refused_text_keeps_its_lines() {
    for stray in [
        "\n file:iod id=\"b\"\n c:d\n",
        "file:///etc/passwd\r\nx\n\n",
        "<Title>\nfile:///k\ny</Title>\n",
    ] {
        let text = mpd_with(stray, stray, NUMBERED, "", "");
        let p = plan(&text, AT, ALL);
        let out = run(&p, &text);
        assert_same_lines(&text, &out.text);
        assert!(!out.text.contains("file:"), "{}", out.text);
        assert_eq!(out.refused.len(), 2, "{stray:?}");
        assert_faithful(&p, &out.text, stray);
    }
}

/// Saut de ligne dans la valeur d'un attribut d'adresse, au début ou à la fin : l'adresse est réécrite, jamais
/// refusée, et le saut suit le guillemet fermant.
#[covers("COPY.PLAY.01")]
#[test]
fn line_break_in_an_address_attribute_loses_nothing() {
    for (before, after) in [("\n", ""), ("", "\n"), ("\r\n", "\n\n")] {
        for set in [
            format!(
                "<SegmentTemplate duration=\"2\" initialization=\"{before}init.mp4{after}\" media=\"{before}seg-$Number$.m4s{after}\"/>"
            ),
            format!(
                "<SegmentList duration=\"4\"><Initialization sourceURL=\"{before}http://h.test/i.mp4{after}\"/><SegmentURL media=\"{before}http://h.test/s.m4s{after}\"/></SegmentList>"
            ),
        ] {
            let text = mpd_with("", "", &set, "", "");
            for chosen in [ALL, &|r| r.rep == 0] {
                let p = plan(&text, AT, chosen);
                let out = run(&p, &text);
                assert_same_lines(&text, &out.text);
                assert_eq!(
                    (out.refused.len(), out.uncopiable.len()),
                    (0, 0),
                    "{}",
                    out.text
                );
                assert_faithful(&p, &out.text, &set);
                for u in ma_dash::mpd_uris(&out.text).unwrap() {
                    assert!(!out.text[u.range].contains(['\n', '\r']), "{}", out.text);
                }
            }
        }
    }
}

#[covers("COPY.PLAY.01")]
#[test]
fn mixed_choice_overrides_in_the_representation() {
    let text = mpd_with("", "", NUMBERED, "", "");
    let p = plan(&text, AT, &|r| r.rep == 1);
    let out = run(&p, &text).text;
    let want = mpd_with(
        "",
        "",
        "<SegmentTemplate duration=\"2\" initialization=\"init.mp4\" media=\"seg-$Number%05d$.bin\"/>",
        &format!(
            "<BaseURL>{REFUSED_URI}</BaseURL><SegmentTemplate media=\"{REFUSED_URI}\" initialization=\"{REFUSED_URI}\"/>"
        ),
        "<BaseURL>v2/</BaseURL><SegmentTemplate media=\"seg-$Number%05d$.bin\" initialization=\"init.mp4\"/>",
    );
    assert_eq!(out, want);
    // Une autre extension sous le même modèle : ses propres attributs.
    let text = text.replace("id=\"v1\"", "id=\"v1\" mimeType=\"video/webm\"");
    let p = plan(&text, AT, ALL);
    let out = run(&p, &text).text;
    assert!(
        out.contains("<BaseURL>v2/</BaseURL><SegmentTemplate media=\"seg-$Number%05d$.webm\" initialization=\"init.webm\"/></Representation>"),
        "{out}"
    );
    // Préfixe d'espace de noms : l'élément inséré le porte.
    let text = "<m:MPD xmlns:m=\"urn:mpeg:dash:schema:mpd:2011\" mediaPresentationDuration=\"PT4S\"><m:Period><m:AdaptationSet><m:SegmentTemplate duration=\"2\" media=\"$RepresentationID$-$Number$\"/><m:Representation id=\"a\"/><m:Representation id=\"b\"/></m:AdaptationSet></m:Period></m:MPD>";
    let p = plan(text, AT, &|r| r.rep == 0);
    let out = run(&p, text).text;
    assert!(
        out.contains("<m:Representation id=\"a\"><m:BaseURL>v1/</m:BaseURL><m:SegmentTemplate media=\"seg-$Number%05d$.bin\"/></m:Representation>")
            && out.contains(&format!(
                "<m:SegmentTemplate media=\"{REFUSED_URI}\"/></m:Representation>"
            )),
        "{out}"
    );
}

/// Un init partagé par deux modèles garde un seul nom : les deux Representations le désignent.
#[covers("COPY.PLAY.01")]
#[test]
fn shared_init_is_named_from_the_other_folder() {
    let text = mpd_with(
        "",
        "",
        "<SegmentTemplate duration=\"2\" initialization=\"commun.mp4\" media=\"$RepresentationID$/$Number$\"/>",
        "",
        "",
    );
    let p = plan(&text, AT, ALL);
    let out = run(&p, &text).text;
    assert_faithful(&p, &out, "init partagé");
    assert!(out.contains("\"v1/init.mp4\""), "{out}");
    assert_naive_inside(&out, "manifest.mpd", "init partagé");
}

#[covers("COPY.NAME.01")]
#[test]
fn ids_with_hash_and_dollars_are_never_in_a_name() {
    for id in [
        "a#b", "a?b", "$Number$", "$$", "a&amp;b", "é", "..a", "v0%2F..", "a$Time$",
    ] {
        let text = mpd_with("", "", NUMBERED, "", "").replace("id=\"v0\"", &format!("id=\"{id}\""));
        for chosen in [ALL, &|r| r.rep == 1] {
            let p = plan(&text, AT, chosen);
            let out = run(&p, &text);
            assert_eq!((&out.refused[..], &out.uncopiable[..]), (&[][..], &[][..]));
            assert_faithful(&p, &out.text, id);
            assert_no_server_text(&p, &out.text, id);
            assert_naive_inside(&out.text, "manifest.mpd", id);
        }
        // Copiée, l'identifiant ne reste que dans `@id`.
        let p = plan(&text, AT, ALL);
        let out = run(&p, &text).text;
        let rest = out.replace(&format!("id=\"{id}\""), "");
        assert!(!rest.contains(id), "{out}");
    }
}

/// G6 : une requête qui change à chaque segment est copiée comme une autre.
#[covers("COPY.PLAY.01")]
#[test]
fn changing_query_is_copied() {
    let text = mpd_with(
        "",
        "",
        "<SegmentTemplate duration=\"2\" media=\"s.m4s?r=$RepresentationID$&amp;n=$Number$\" initialization=\"s.m4s?r=$RepresentationID$\"/>",
        "",
        "",
    );
    let p = plan(&text, AT, ALL);
    assert_eq!(p.planned.len(), 2);
    let out = run(&p, &text);
    assert_eq!((out.kept.len(), out.refused.len()), (0, 0));
    assert!(!out.text.contains("http://h.test"), "{}", out.text);
    assert_faithful(&p, &out.text, "requête");
}

/// Deux Period au même contenu, d'attributs `media` et `set`.
fn two_periods(media: &str, timeline: [&str; 2]) -> String {
    let period = |t: &str| {
        format!(
            "<Period duration=\"PT4S\"><AdaptationSet mimeType=\"video/mp4\"><SegmentTemplate media=\"{media}\" initialization=\"i\"><SegmentTimeline>{t}</SegmentTimeline></SegmentTemplate><Representation id=\"r\"/></AdaptationSet></Period>"
        )
    };
    format!(
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">{}{}</MPD>",
        period(timeline[0]),
        period(timeline[1])
    )
}

#[covers("COPY.NAME.01")]
#[test]
fn two_periods_share_one_folder() {
    for media in ["$RepresentationID$/$Number$", "$Time$"] {
        let text = two_periods(
            media,
            [
                "<S t=\"0\" d=\"2\" r=\"1\"/>",
                "<S t=\"4\" d=\"2\" r=\"1\"/>",
            ],
        );
        let p = plan(&text, AT, ALL);
        assert_eq!(p.planned.len(), 2);
        let folders: HashSet<&String> = p.folders.values().collect();
        assert_eq!(folders.len(), 1, "{media}");
        assert_faithful(&p, &run(&p, &text).text, media);
    }
}

#[covers("COPY.NAME.01")]
#[test]
fn number_and_time_give_a_folder_per_period() {
    let text = two_periods(
        "$Number$-$Time$",
        [
            "<S t=\"0\" d=\"2\" r=\"1\"/>",
            "<S t=\"4\" d=\"2\" r=\"1\"/>",
        ],
    );
    let p = plan(&text, AT, ALL);
    let folders: HashSet<&String> = p.folders.values().collect();
    assert_eq!((folders.len(), p.planned.len()), (2, 2));
    // Aucun nom pour deux adresses.
    let segs: HashSet<&LocalName> = p.planned.values().flat_map(|(_, s)| s).collect();
    assert_eq!(segs.len(), 4);
    assert_faithful(&p, &run(&p, &text).text, "les deux");
}

/// Élargir le choix ne renomme rien.
#[covers("COPY.NAME.01")]
#[test]
fn wider_choice_keeps_the_names() {
    for (name, text) in forms() {
        let few = plan(&text, AT, &|r| r.rep == 0);
        let all = plan(&text, AT, ALL);
        assert_eq!(few.folders, all.folders, "{name}");
        for (r, names) in &few.planned {
            assert_eq!(all.planned.get(r), Some(names), "{name}");
        }
    }
}

const FIRST: RepRef = RepRef {
    period: 0,
    set: 0,
    rep: 0,
};
const SECOND: RepRef = RepRef { rep: 1, ..FIRST };

/// VLC retire tout le morceau « v2/media.mp4 » : l'oracle le voit sortir.
#[covers("COPY.NAME.01")]
#[test]
fn vlc_reader_drops_whole_components() {
    let text = mpd_with(
        "",
        "",
        "<SegmentBase><Initialization sourceURL=\"../v1/init.mp4\"/></SegmentBase>",
        "<BaseURL>v2/media.mp4</BaseURL>",
        "",
    );
    let seen = naive::vlc(&text, "/d/copie/manifest.mpd");
    assert!(seen.contains("/d/v1/init.mp4"), "{seen:?}");
    assert!(seen.contains("/d/copie/v2/media.mp4"), "{seen:?}");
}

/// Un init séparé, partagé par deux fichiers entiers : un dossier pour tous, jamais de « .. ».
#[covers("COPY.PLAY.01")]
#[test]
fn separate_init_shares_the_folder_of_its_files() {
    let base = |v: &str| format!("<BaseURL>{v}</BaseURL>");
    let init = "<Initialization sourceURL=\"i.mp4\"/>";
    let set = format!("<SegmentBase indexRange=\"10-20\">{init}</SegmentBase>");
    let text = mpd_with("", "", &set, &base("f0.mp4"), &base("f1.mp4"));
    let p = plan(&text, AT, ALL);
    let out = run(&p, &text);
    assert_eq!(out.uncopiable, []);
    assert_eq!(p.folders[&FIRST], p.folders[&SECOND]);
    assert_faithful(&p, &out.text, "init séparé");
    assert_no_server_text(&p, &out.text, "init séparé");

    // Rangé ailleurs par une autre sorte de déclaration : dite, l'autre est copiée.
    let list = format!("<SegmentList>{init}<SegmentURL media=\"1.m4s\"/></SegmentList>");
    let own = format!("{}<SegmentBase>{init}</SegmentBase>", base("f1.mp4"));
    let text = mpd_with("", "", "", &list, &own);
    let mut p = plan(&text, AT, ALL);
    let out = run(&p, &text);
    assert_eq!(out.uncopiable, [(SECOND, Uncopiable::InitElsewhere)]);
    p.planned.remove(&SECOND);
    assert_faithful(&p, &out.text, "init ailleurs");
    assert_no_server_text(&p, &out.text, "init ailleurs");
}

/// Une seconde `BaseURL` ne mène jamais au serveur, quel que soit le choix.
#[covers("COPY.PLAY.01")]
#[test]
fn alternates_stay_in_the_copy() {
    let two = |v: &str| format!("<BaseURL>{v}/</BaseURL><BaseURL>http://cdn.test/{v}/</BaseURL>");
    let set = format!("{}{NUMBERED}", two("set"));
    let text = mpd_with(&two("mpd"), &two("period"), &set, &two("r0"), &two("r1"));
    for chosen in [ALL, &|r| r.rep == 0, &|_| false] {
        let p = plan(&text, AT, chosen);
        let out = run(&p, &text);
        assert!(!out.text.contains("cdn.test"), "{}", out.text);
        assert!(out.kept.is_empty() && out.refused.is_empty());
        assert_faithful(&p, &out.text, "secondes");
    }
}

/// Un modèle hérité est redit dans chaque Representation copiée, durées et timeline exceptées ; une
/// liste héritée a des noms complets : les deux se lisent sans la `BaseURL` de la Representation.
#[covers("COPY.PLAY.01")]
#[test]
fn inherited_declarations_are_read_without_the_representation_base() {
    let text = mpd_with("", NUMBERED, "", "", "");
    let p = plan(&text, AT, ALL);
    let out = run(&p, &text).text;
    let own = "<SegmentTemplate media=\"seg-$Number%05d$.bin\" initialization=\"init.mp4\"/>";
    assert_eq!(out.matches(own).count(), 2, "{out}");

    let list = "<SegmentList duration=\"2\"><Initialization sourceURL=\"i\"/><SegmentURL media=\"a\"/><SegmentURL media=\"b\"/></SegmentList>";
    let text = mpd_with("", "", list, "", "");
    let p = plan(&text, AT, ALL);
    let out = run(&p, &text).text;
    assert!(
        out.contains("sourceURL=\"v1/init.mp4\"") && out.contains("media=\"v1/seg-00002.bin\""),
        "{out}"
    );
    assert_eq!(out.matches("<BaseURL>./</BaseURL>").count(), 2, "{out}");
    assert_faithful(&p, &out, "liste héritée");
}

/// Init ou segment incalculable : dit par `localize`, avec sa raison, une seule fois.
#[covers("COPY.PLAY.01")]
#[test]
fn uncomputable_addresses_are_said_with_their_reason() {
    let local = || RepFate::Local {
        folder: "v1".to_owned(),
        media: Media::Segment,
    };
    for (own, why) in [
        (
            "<SegmentTemplate media=\"$Number$\" initialization=\"http://[\"/>",
            Uncopiable::Init,
        ),
        (
            "<SegmentTemplate media=\"http://[$Number$\"/>",
            Uncopiable::Segment(0),
        ),
        (
            "<SegmentTemplate media=\"http://[\"/>",
            Uncopiable::Segment(0),
        ),
        (
            "<SegmentList><Initialization sourceURL=\"a\" range=\"9-1\"/><SegmentURL media=\"a\"/></SegmentList>",
            Uncopiable::Init,
        ),
        (
            "<SegmentList><SegmentURL media=\"a\"/><SegmentURL media=\"http://[\"/></SegmentList>",
            Uncopiable::Segment(1),
        ),
    ] {
        let set = if own.contains("List") { "" } else { NUMBERED };
        let text = mpd_with("", "", set, own, "<SegmentTemplate media=\"$Number$\"/>");
        let mut p = plan(&text, AT, ALL);
        // Même la ressource qui se calcule a son nom.
        p.names.name(
            "v1",
            Role::Segment,
            Media::Segment,
            &p.at.join("a").unwrap(),
        );
        p.fates.insert(FIRST, local());
        p.planned.remove(&FIRST);
        let out = run(&p, &text);
        assert_eq!(out.uncopiable, [(FIRST, why)], "{own}\n{}", out.text);
        assert_eq!(out.refused, [], "{own}");
        assert_no_server_text(&p, &out.text, own);
        assert_faithful(&p, &out.text, own);
    }
}

/// Un nom du modèle tenu par une autre adresse : la Representation n'est pas écrite fausse.
#[covers("COPY.NAME.01")]
#[test]
fn template_names_of_another_address_are_unfaithful() {
    let text = mpd_with("", "", "", NUMBERED, "<BaseURL>f</BaseURL>");
    let mut p = plan(&text, AT, ALL);
    let mut names = Names::new();
    names.name(
        "v1",
        Role::Numbered(1),
        Media::Other,
        &u("http://h.test/autre"),
    );
    for url in ["v0/init.mp4", "f"] {
        names.name("v1", Role::Init, Media::Other, &p.at.join(url).unwrap());
    }
    p.names = names;
    assert_eq!(run(&p, &text).uncopiable, [(FIRST, Uncopiable::Unfaithful)]);
}

/// La place ne compte que le texte rendu.
#[covers("COPY.PLAY.01")]
#[test]
fn room_is_the_text_returned() {
    let mut all = corpus();
    all.extend(forms().into_iter().map(|(n, t)| (n.to_owned(), t)));
    for (name, text) in all {
        let p = plan(&text, AT, ALL);
        let n = run(&p, &text).text.len() as u64;
        let mut room = n + 7;
        let cancel = AtomicBool::new(false);
        let out = localize(
            &text, &p.model, &p.at, &p.fates, &p.names, &mut room, &cancel,
        );
        assert!(out.is_ok(), "{name}");
        assert_eq!(room, 7, "{name}");
        assert!(try_run(&p, &text, n - 1, false).is_err(), "{name}");
    }
}

/// Un petit MPD dont chaque adresse résolue est longue : la mémoire est bornée.
#[covers("COPY.PLAY.01")]
#[test]
fn kept_addresses_are_bounded() {
    let long = format!("<BaseURL>http://h.test/{}/</BaseURL>", "x".repeat(4_000));
    let urls = "<SegmentURL media=\"a\"/>".repeat(34_000);
    let list = format!("<SegmentList>{urls}</SegmentList>");
    let text = mpd_with(&long, "", "", &list, "<BaseURL>f</BaseURL>");
    let mut p = plan(&text, AT, &|_| false);
    let over = |r| {
        matches!(
            r,
            Err(CopyError::ManifestBudget {
                cause: BudgetCause::Rewrite,
                ..
            })
        )
    };
    assert!(try_run(&p, &text, u64::MAX, false).is_ok(), "non choisie");
    // Copiée sans nom : chaque adresse est refusée, et dite.
    let local = RepFate::Local {
        folder: "v1".to_owned(),
        media: Media::Segment,
    };
    p.fates.insert(FIRST, local);
    assert!(over(try_run(&p, &text, u64::MAX, false)), "refusées");
}

/// Ce qui ne se copie pas est dit, avec sa raison ; le reste est copié.
#[covers("COPY.PLAY.01")]
#[test]
fn uncopiable_representation_says_why() {
    let text = mpd_with(
        "",
        "",
        NUMBERED,
        "<SegmentTemplate media=\"$Inconnu$\"/>",
        "",
    );
    let mut p = plan(&text, AT, ALL);
    let bad = RepRef {
        period: 0,
        set: 0,
        rep: 0,
    };
    assert_eq!(p.fates[&bad], RepFate::Refused);
    assert_eq!(pattern(&p.model, &p.at, bad), None);
    let local = RepFate::Local {
        folder: "v1".to_owned(),
        media: Media::Segment,
    };
    p.fates.insert(bad, local);
    let out = run(&p, &text);
    let [(rep, Uncopiable::Addressing(why))] = &out.uncopiable[..] else {
        panic!("{:?}", out.uncopiable);
    };
    assert_eq!((*rep, why.def.id), (bad, "dash-template-invalid"));
    assert!(!out.text.contains("Inconnu"), "{}", out.text);
    assert_faithful(&p, &out.text, "l'autre");
    assert_no_server_text(&p, &out.text, "refusée");
}

/// Un modèle partagé ne se redit pas quand rien ne change, et les adresses gardées en ligne sont
/// rendues une fois.
#[covers("COPY.PLAY.01")]
#[test]
fn remote_addresses_are_told() {
    let text = mpd_with(
        "<Location>m2.mpd</Location><BaseURL>x/</BaseURL><BaseURL>//cdn.test/x/</BaseURL><UTCTiming schemeIdUri=\"urn:mpeg:dash:utc:http-iso:2014\" value=\"/t file:///etc/passwd\"/>",
        "",
        &format!(
            "<ContentProtection schemeIdUri=\"u\"><Laurl>skd://cle</Laurl><Laurl>file:///k</Laurl></ContentProtection>{NUMBERED}"
        ),
        "",
        "",
    );
    let p = plan(&text, AT, ALL);
    let out = run(&p, &text);
    let kept: Vec<&str> = out.kept.iter().map(Url::as_str).collect();
    // Une licence garde son schéma, comme en HLS : il n'ouvre pas de fichier.
    assert_eq!(kept, ["http://h.test/a/b/m2.mpd", "skd://cle"]);
    assert_eq!(out.refused.len(), 2, "{:?}", out.refused);
    assert!(!out.text.contains("file:"), "{}", out.text);
    assert_faithful(&p, &out.text, "distantes");
}

/// Éléments que `FFmpeg` lirait sans leur espace de noms ou leur casse, ou dans un commentaire coupé.
#[covers("COPY.PLAY.01")]
#[test]
fn ornaments_never_open_a_file() {
    for v0 in [
        "<x:BaseURL xmlns:x=\"urn:x\">../../../e</x:BaseURL>",
        "<baseurl>/etc/passwd</baseurl>",
        "<BaseURL>..<!--c-->/..<![CDATA[/../e]]></BaseURL>",
        "<BaseURL>&#x2028;http://h.test/</BaseURL>",
        "<BaseURL>.&amp;./</BaseURL>",
        "<BaseURL xml:base=\"/etc/\">x/</BaseURL>",
        "<SegmentTemplate media=\"a\" media=\"../../../../e\"/>",
        "<segmenttemplate media=\"../../../../e\"/>",
        "<Label><SegmentTemplate media=\"../../../../e\"/></Label>",
        "<SegmentTemplate MEDIA=\"../../../../e\"/>",
        "<SegmentTemplate media=\"/e\"/><SegmentTemplate/>",
    ] {
        let text = mpd_with("", "", NUMBERED, v0, "");
        for chosen in [ALL, &|r| r.rep == 1] {
            let p = plan(&text, AT, chosen);
            let out = run(&p, &text);
            assert_no_server_text(&p, &out.text, v0);
            assert_faithful(&p, &out.text, v0);
            assert_naive_inside(&out.text, "manifest.mpd", v0);
            // Seule lecture possible, même pour un lecteur d'espaces de noms.
            assert_eq!(
                ma_dash::plain_mpd(&out.text, &mut || false)
                    .unwrap()
                    .unwrap(),
                out.text
            );
        }
    }
}

/// Tirage au hasard ([`random_mpd`]) : le lecteur naïf ne sort jamais de la copie, quel que soit le
/// choix, et ce qui est copié est désigné. `MA_MPD_RANDOM_SECS` : durée du tirage (à défaut, un nombre
/// fixe de tirages) ; `MA_MPD_RANDOM_SEED` : graine.
#[covers("COPY.PLAY.01")]
#[covers("COPY.NAME.01")]
#[test]
fn random_mpds_stay_inside() {
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let secs = env("MA_MPD_RANDOM_SECS");
    let seed = env("MA_MPD_RANDOM_SEED").unwrap_or(0x5_2026);
    let mut rng = Rng(seed | 1);
    let start = std::time::Instant::now();
    let (mut drawn, mut unread, mut local) = (0, 0, 0);
    while secs.map_or(drawn < 1_000, |s| start.elapsed().as_secs() < s) {
        drawn += 1;
        let text = random_mpd(&mut rng);
        let from = format!("graine {seed}, tirage {drawn}\n{text}");
        if ma_dash::parse_str(&text, &u(AT)).is_err() {
            unread += 1;
            continue;
        }
        let which = rng.below(4);
        let p = plan(&text, AT, &|r| match which {
            0 => r.rep == 0,
            1 => r.rep == 1,
            _ => true,
        });
        let out = match try_run(&p, &text, u64::MAX, false) {
            Ok(out) => out,
            Err(CopyError::Net(e)) if e.kind == NetErrorKind::Protocol => {
                unread += 1;
                continue;
            }
            Err(e) => panic!("{e:?} {from}"),
        };
        assert_eq!(out.uncopiable, [], "{from}\n{}", out.text);
        assert_no_server_text(&p, &out.text, &from);
        assert_faithful(&p, &out.text, &from);
        assert_naive_inside(&out.text, "manifest.mpd", &from);
        assert_only_the_copy_remains(&p, &out.text, &from);
        assert_eq!(
            text.matches('\n').count(),
            out.text.matches('\n').count(),
            "{from}"
        );
        local += usize::from(!p.planned.is_empty());
    }
    eprintln!("{drawn} tirages : {unread} illisibles, {local} copies à ressource locale");
    if secs.is_none() {
        assert!(local > 300 && unread < 300, "{local}, {unread}");
    }
}

/// 200 000 `SegmentURL` à une adresse chacune ; place, travail et annulation bornés.
#[covers("COPY.PLAY.01")]
#[test]
fn bounded_and_cancellable() {
    use std::fmt::Write as _;
    let n = usize::try_from(ma_dash::MAX_SEGMENTS_PER_REPRESENTATION).unwrap();
    let mut list = String::from("<SegmentList>");
    for k in 0..n {
        write!(list, "<SegmentURL media=\"http://cdn.test/s/{k}.m4s\"/>").unwrap();
    }
    list.push_str("</SegmentList>");
    let text = mpd_with("", "", "", &list, "<BaseURL>f</BaseURL>");
    let p = plan(&text, AT, ALL);
    let t0 = std::time::Instant::now();
    let out = run(&p, &text).text;
    let all = t0.elapsed();
    eprintln!("{n} SegmentURL : {all:?}");
    assert!(all < Duration::from_secs(60), "{all:?}");
    assert_eq!(out.matches("\"seg-").count(), n);
    assert_faithful(&p, &out, "200 000");
    assert!(matches!(
        try_run(&p, &text, text.len() as u64 / 4, false),
        Err(CopyError::ManifestBudget {
            cause: BudgetCause::Rewrite,
            ..
        })
    ));
    assert!(matches!(
        try_run(&p, &text, u64::MAX, true),
        Err(CopyError::Net(ref e)) if e.kind == NetErrorKind::Cancelled
    ));

    // Annulée en cours : moins de 500 ms, à toute étape.
    let cancel = AtomicBool::new(false);
    // Pendant les adresses, puis pendant la relecture.
    for part in [1, 4, 7, 9] {
        cancel.store(false, Ordering::Relaxed);
        std::thread::scope(|s| {
            let job = s.spawn(|| {
                let mut room = u64::MAX;
                let r = localize(
                    &text, &p.model, &p.at, &p.fates, &p.names, &mut room, &cancel,
                );
                (r.is_err(), std::time::Instant::now())
            });
            std::thread::sleep(all * part / 10);
            let t0 = std::time::Instant::now();
            cancel.store(true, Ordering::Relaxed);
            let (_, end) = job.join().unwrap();
            let late = end.saturating_duration_since(t0);
            eprintln!("{part}/10 : {late:?}");
            assert!(late < Duration::from_millis(500), "{part}/10 : {late:?}");
        });
    }

    // Attaque : une longue liste héritée par beaucoup de Representations non choisies.
    let mut urls = String::new();
    for k in 0..20_000 {
        write!(urls, "<SegmentURL media=\"{k}\"/>").unwrap();
    }
    let many = "<Representation id=\"x\"/>".repeat(20_000);
    let text = mpd_with(
        "",
        "",
        &format!("<SegmentList>{urls}</SegmentList>{many}"),
        "",
        "",
    );
    let p = plan(&text, AT, &|_| false);
    let t0 = std::time::Instant::now();
    assert!(matches!(
        try_run(&p, &text, 256 << 20, false),
        Err(CopyError::ManifestBudget {
            cause: BudgetCause::Rewrite,
            ..
        })
    ));
    eprintln!("attaque : {:?}", t0.elapsed());
    assert!(t0.elapsed() < Duration::from_secs(60), "{:?}", t0.elapsed());
}
