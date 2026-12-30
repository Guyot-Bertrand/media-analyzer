//! Essais de la copie d'un MPD (`NET.DL.03`) : lecteur naïf, formes hostiles, bornes, destination.

use super::super::place::check;
use super::super::*;
use localize::{assert_mpd_stays_inside, try_all};

mod localize;

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

/// Destination fictive des essais de MPD (rien n'y est écrit).
const ROOT: &str = "/home/demo/copie";
/// Place d'un MPD chez un lecteur qui garderait les chemins du serveur.
const SERVED: &str = "h.test/a/m.mpd";

/// MPD d'une Period, d'un `AdaptationSet` et de deux Representations `v0` et `v1`.
fn mpd_with(mpd: &str, period: &str, set: &str, v0: &str, v1: &str) -> String {
    format!(
        "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" mediaPresentationDuration=\"PT4S\">\n{mpd}\n<Period>\n{period}\n<AdaptationSet>\n{set}\n<Representation id=\"v0\" bandwidth=\"100\">{v0}</Representation>\n<Representation id=\"v1\" bandwidth=\"200\">{v1}</Representation>\n</AdaptationSet>\n</Period>\n</MPD>\n"
    )
}

const NUMBERED: &str = "<SegmentTemplate duration=\"2\" initialization=\"$RepresentationID$/init.mp4\" media=\"$RepresentationID$/$Number$.m4s\"/>";

/// Attribut répété sur un seul `SegmentURL` : il n'en reste qu'un, aucune borne par élément n'est à
/// tenir.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn repeated_attributes_are_kept_once() {
    let many = "media=\"a\" ".repeat(10_000);
    let list = format!("<SegmentList><SegmentURL {many}/><SegmentURL media=\"b\"/></SegmentList>");
    let out = try_all(&mpd_with("", "", "", &list, "")).unwrap();
    assert_eq!(out.matches("media=").count(), 2, "{} octets", out.len());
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

/// MPD au budget réel (P17) : 200 000 `SegmentURL` à URI absolues sur une ligne, puis une liste
/// héritée par 5 Representations à `BaseURL` propre (un million de places).
#[ma_trace::covers("NET.DL.03")]
#[test]
#[ignore = "lent : 200 000 SegmentURL, un million de places ; à lancer avant une fusion qui touche copy.rs"]
fn mpd_budget_real_constants() {
    use std::fmt::Write as _;

    let n = usize::try_from(ma_dash::MAX_SEGMENTS_PER_REPRESENTATION).unwrap();
    let mut list = String::from("<SegmentList>");
    for k in 0..n {
        write!(list, "<SegmentURL media=\"http://cdn.test/s/{k}.m4s\"/>").unwrap();
    }
    list.push_str("</SegmentList>");
    let text = mpd_with("", "", "", &list, "<BaseURL>f</BaseURL>").replace('\n', " ");
    ma_testkit::reset_vm_hwm();
    let before = ma_testkit::vm_hwm();
    let t0 = std::time::Instant::now();
    let out = try_all(&text).unwrap();
    let (time, grown) = (t0.elapsed(), ma_testkit::vm_hwm().saturating_sub(before));
    println!(
        "{n} SegmentURL, {} octets : {time:?}, {grown} octets",
        text.len()
    );
    assert_eq!(out.matches("\"seg-").count(), n);
    assert!(time < Duration::from_secs(60), "{time:?}");
    assert!(grown < 1 << 30, "{grown}");

    let (mut list, mut five) = (String::from("<SegmentList>"), String::new());
    for k in 0..n - 1 {
        write!(list, "<SegmentURL media=\"{k}\"/>").unwrap();
    }
    list.push_str("</SegmentList>");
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
        &format!("{list}{five}"),
        "<BaseURL>f/</BaseURL>",
        "",
    );
    ma_testkit::reset_vm_hwm();
    let t0 = std::time::Instant::now();
    let r = try_all(&text);
    let time = t0.elapsed();
    println!(
        "un million de places : {time:?}, pic {} octets, {:?}",
        ma_testkit::vm_hwm(),
        r.as_ref().map(String::len)
    );
    // Écrites, ou refusées avec leur cause ; jamais sans fin.
    assert!(matches!(r, Ok(_) | Err(CopyError::ManifestBudget { .. })));
    assert!(time < Duration::from_secs(120), "{time:?}");
}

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
    let at = format!("{ROOT}/{rel}");
    let inside = |p: &String| p == ROOT || p.starts_with(&format!("{ROOT}/"));
    naive::opened(text, &at).into_iter().find(|p| !inside(p))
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
            assert_mpd_stays_inside(&text, &format!("{what}, {id}"));
        }
    }
}

/// Representation ou niveau d'un autre espace, dont hérite le modèle de l'`AdaptationSet`.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn stray_representations_stay_inside() {
    for stray in [
        "<x:Representation xmlns:x=\"urn:x\" id=\"../../..\"/>",
        "<representation ID=\"../../..\"/>",
        "<x:Group xmlns:x=\"urn:x\"><Representation id=\"../../..\"/></x:Group>",
        "<Representation xmlns:x=\"urn:x\" id=\"v2\" x:id=\"../../..\"/>",
    ] {
        let set = format!("<SegmentTemplate media=\"$RepresentationID$/s.mp4\"/>{stray}");
        assert_mpd_stays_inside(&mpd_with("", "", &set, "", ""), stray);
    }
}

/// `FFmpeg` substitue en plusieurs passes : une valeur insérée peut nommer, seule ou avec le texte
/// qui l'entoure, l'identifiant d'une passe suivante, et y faire entrer un `@bandwidth` hostile.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn chained_identifiers_stay_inside() {
    let up = "/../../../../../../";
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
                seen += usize::from(naive_escape(&text, SERVED).is_some());
                assert_mpd_stays_inside(&text, &format!("{media}, {id}, {rep}"));
            }
        }
    }
    assert!(seen >= 20, "l'oracle voit les sorties : {seen}");
}

/// `BaseURL` relative que `FFmpeg` relit comme du XML : « &…; » y disparaît, avec les dossiers qu'on
/// y comptait ; une libxml2 récente retire aussi « & » seul, et `.&.` se lit alors « .. ».
#[ma_trace::covers("NET.DL.03")]
#[test]
fn ampersands_in_a_baseurl_stay_inside() {
    let list = |m: &str| format!("<SegmentList><SegmentURL media=\"{m}\"/></SegmentList>");
    let forms = [
        ("../&amp;y;/z/", "../../../secret.mp4"),
        ("../x&amp;y;/z/", "../../../secret.mp4"),
        ("../x&amp;y/z;/", "../../../secret.mp4"),
        ("../&#38;y;/z/", "../../../secret.mp4"),
        ("../<![CDATA[&y;]]>/z/", "../../../secret.mp4"),
        ("../&amp;y;&amp;x;/z/", "../../../secret.mp4"),
        ("&amp;/hors/prive/", "v.mp4"),
        ("../.&amp;./", "../secret.mp4"),
        ("&amp;.&amp;./&amp;../", "../secret.mp4"),
        ("<![CDATA[.&.]]>/x/", "../../../secret.mp4"),
        ("x/&amp;/", "../../../../secret.mp4"),
        ("&amp;&amp;/", "../../secret.mp4"),
        ("&#38;/hors/", "v.mp4"),
    ];
    for (v, media) in forms {
        for level in 0..4 {
            let b = format!("<BaseURL>{v}</BaseURL>");
            let at = |n: usize| if n == level { b.as_str() } else { "" };
            let rep = format!("{}{}", at(3), list(media));
            let text = mpd_with(at(0), at(1), at(2), &rep, "");
            let from = format!("{v} (niveau {level})");
            assert!(naive_escape(&text, SERVED).is_some(), "l'oracle : {from}");
            assert_mpd_stays_inside(&text, &from);
        }
    }
}

/// Adresse absolue précédée d'un blanc (U+2028, espace, fin de ligne) : `FFmpeg` n'y voit pas
/// `http` et ouvre le texte comme un fichier du dossier courant.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn leading_blank_never_hides_an_address() {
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
            assert!(naive_escape(&text, SERVED).is_some(), "l'oracle : {text}");
            assert_mpd_stays_inside(&text, &format!("{blank:?}"));
        }
    }
}

/// Destination que des lecteurs lisent autrement que le disque : refusée avec sa cause, pour un MPD
/// comme pour une playlist, sauf l'identifiant de modèle. « & » admis (« Tom & Jerry », `R&D`), sauf
/// si un dossier, ses « & » retirés, est vide, « . » ou « .. », ou si le chemin nomme alors un
/// identifiant.
#[ma_trace::covers("NET.DL.03")]
#[ma_trace::covers("COPY.PATH.01")]
#[test]
fn hostile_destinations_refused() {
    use LocationCause::{Character, Dots, Identifier};
    let amp = Some(Character('&'));
    for (root, want) in [
        ("/home/demo/copie #1", Some(Character('#'))),
        ("/home/demo?/copie", Some(Character('?'))),
        ("/home/demo/x\\y", Some(Character('\\'))),
        ("/home/demo/x\ty", Some(Character('\t'))),
        ("/home/demo/copie & 1;", amp),
        ("/home/demo/a&b/c;d", amp),
        ("/home/%2e%2e/copie", Some(Dots)),
        ("/home/%2E/copie", Some(Dots)),
        ("/home/$RepresentationID$/copie", Some(Identifier)),
        ("/home/demo/x$Time%05d$", Some(Identifier)),
        ("/home/demo/$Num&ber$/copie", Some(Identifier)),
        ("/home/demo/$&RepresentationID&$", Some(Identifier)),
        ("/home/demo/&", amp),
        ("/home/demo/&&&/copie", amp),
        ("/home/demo/.&./copie", amp),
        ("/home/demo/&.", amp),
        ("/home/demo/&.&.&", amp),
        ("/home/demo/; 100 % (é) : $1 & co|", None),
        ("/home/demo/Tom & Jerry (R&D) [v2]", None),
        ("/home/demo/l'été (1)/c + d", None),
        ("/home/demo/&co/a&", None),
        ("/home/demo/...&", None),
        ("/home/demo/日本語・한국어/$time", None),
        (ROOT, None),
    ] {
        for format in [ManifestKind::Hls, ManifestKind::Dash] {
            let got = match check(format, Path::new(root)) {
                Ok(_) => None,
                Err(CopyError::Location { cause }) => Some(cause),
                Err(e) => panic!("{root} : {e:?}"),
            };
            let hls = format == ManifestKind::Hls;
            let want = want.filter(|c| !(hls && *c == Identifier));
            assert_eq!(got, want, "{format:?}, {root}");
        }
    }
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
    let dash = |p: &str| check_destination(ManifestKind::Dash, &real.join(p));
    dash("lien/../copies").unwrap();
    assert!(matches!(
        dash("simple/copies"),
        Err(CopyError::Location {
            cause: LocationCause::Character('&'),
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
    "origine/",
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
const IDS: &[&str] = &[
    "origine",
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
