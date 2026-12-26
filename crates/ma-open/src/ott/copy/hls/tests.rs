//! Essais des lectures divergentes d'une playlist copiée (`NET.DL.02`) : lecteur naïf écrit d'après
//! ce que `FFmpeg` 6.1 ouvre (`strace`), copie formée par le plan et le contrôle final réels.

use super::super::*;

const ROOT: &str = "/home/demo/copie";
/// Adresse de la playlist des essais : 3 dossiers sous la destination (`h.test/a/b`).
const AT: &str = "http://h.test/a/b/p.m3u8";
const OUT: &str = "../../../../secret.ts";

fn u(s: &str) -> Url {
    Url::parse(s).unwrap()
}

/// Copie d'une playlist média `text` demandée en `at` : texte écrit et URL refusées, par le plan
/// (sans réseau) puis le contrôle final.
fn copied(text: &str, at: &str) -> (String, Vec<Url>) {
    let (at, cancel) = (u(at), AtomicBool::new(false));
    let mut b = Builder::new(PlanLimits::default());
    let text = text.to_owned();
    match ma_hls::parse(&text, &at).unwrap().0 {
        Playlist::Media(m) => b.media(&at, &at, (text, None), &m, &cancel).unwrap(),
        Playlist::Master(_) => assert!(b.playlist(&at, &at, (text, None)).unwrap()),
    }
    let (rel, text, _) = b.finish(&cancel).unwrap().remove(0);
    let r = confined(&text, &rel, b.items.iter().map(|i| i.rel.as_path()));
    let mut refused: Vec<Url> = b.missing.list.into_iter().map(|m| m.url).collect();
    refused.extend(r.refused);
    (r.text.unwrap_or(text), refused)
}

/// Contrôle final seul, pour un plan des noms `rels`.
fn confined<'a>(text: &str, rel: &Path, rels: impl Iterator<Item = &'a Path>) -> Rewritten {
    let allowed = Allowed {
        root: Path::new(ROOT),
        rels: rels.collect(),
        names: mpd::Names::default(),
        unusable: mpd::Names::default(),
    };
    let (mut room, cancel) = (u64::MAX, AtomicBool::new(false));
    confine(
        ManifestKind::Hls,
        text,
        &Path::new(ROOT).join(rel),
        &allowed,
        &mut room,
        &cancel,
        &u(AT),
    )
    .unwrap()
}

/// URI qu'un lecteur naïf (`FFmpeg`) voit dans `text` : lignes finies par LF, CR ou NUL, blancs
/// gardés en tête, 4095 octets au plus ; attributs séparés aussi par des blancs, « \ » qui protège le
/// caractère suivant.
fn naive_uris(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.split(['\n', '\r', '\0']) {
        let line = &line[..line.floor_char_boundary(4095)];
        let line = line.trim_end_matches([' ', '\t', '\x0b', '\x0c']);
        if line.is_empty() {
            continue;
        }
        if !line.starts_with('#') {
            out.push(line.to_owned());
            continue;
        }
        let Some((_, list)) = line.split_once(':').filter(|_| line.starts_with("#EXT")) else {
            continue;
        };
        let mut rest = list.chars().peekable();
        let blank = |c: char| c == ',' || matches!(c, ' ' | '\t' | '\x0b' | '\x0c');
        loop {
            while rest.next_if(|c| blank(*c)).is_some() {}
            let mut key = String::new();
            let mut found = false;
            for c in rest.by_ref() {
                if c == '=' {
                    found = true;
                    break;
                }
                key.push(c);
            }
            if !found {
                break;
            }
            let mut value = String::new();
            if rest.next_if_eq(&'"').is_some() {
                while let Some(c) = rest.next() {
                    match c {
                        '"' => break,
                        '\\' => value.extend(rest.next()),
                        _ => value.push(c),
                    }
                }
            } else {
                while let Some(c) = rest.next_if(|c| !blank(*c)) {
                    value.push(c);
                }
            }
            if key == "URI" && !value.is_empty() {
                out.push(value);
            }
        }
    }
    out
}

/// Fichier que la copie écrit à un autre titre que celui de ressource : original, partiel, origine.
/// Casse et points de fin ne comptent pas (systèmes de fichiers de Windows).
fn derived(path: &str) -> bool {
    let name = path.trim_end_matches(['.', ' ']).to_lowercase();
    [".orig", ".part", ".media-analyzer-origin"]
        .iter()
        .any(|s| name.ends_with(s))
}

/// Premier fichier ouvert hors de `root`, ou que la copie n'a pas écrit comme une ressource.
fn naive_escape(text: &str, root: &str, rel: &str) -> Option<String> {
    let inside = |p: &String| p.starts_with(&format!("{root}/")) && !derived(p);
    naive_opened(text, root, rel)
        .into_iter()
        .find(|p| !inside(p))
}

/// Fichier hors de `root` atteint depuis la playlist `rel` en suivant chaque URI vers un voisin
/// (`files` : nom sous `root`, texte), quel que soit son nom.
fn naive_reach(files: &[(&str, &str)], root: &str, rel: &str) -> Option<String> {
    let (mut next, mut seen) = (vec![format!("{root}/{rel}")], Vec::new());
    while let Some(at) = next.pop() {
        let Some(rel) = at.strip_prefix(&format!("{root}/")) else {
            return Some(at);
        };
        if let Some((_, text)) = files.iter().find(|(n, _)| *n == rel)
            && !seen.contains(&at)
        {
            next.extend(naive_opened(text, root, rel));
            seen.push(at);
        }
    }
    None
}

/// Fichiers qu'un lecteur naïf ouvrirait pour la playlist rangée en `rel` : base
/// entière, ou coupée au premier « ? » ou « # » ; URI jointe sans être décodée, puis réduite comme
/// le noyau (« // » ne compte pas) ; schéma inconnu ou `http(s)` : aucun fichier.
fn naive_opened(text: &str, root: &str, rel: &str) -> Vec<String> {
    let mut out = Vec::new();
    let full = format!("{root}/{rel}");
    let cut = full.split(['?', '#']).next().unwrap();
    for uri in naive_uris(text) {
        let lower = uri.to_ascii_lowercase();
        for wrapper in ["file:", "crypto:", "concat:", "subfile,", "pipe:"] {
            if lower.starts_with(wrapper) {
                out.push(uri.clone());
            }
        }
        let word = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
        if uri.trim_start_matches(word).starts_with(':') {
            continue;
        }
        for base in [&*full, cut] {
            let dir = &base[..=base.rfind('/').unwrap()];
            let joined = if uri.starts_with('/') {
                uri.clone()
            } else {
                format!("{dir}{uri}")
            };
            let mut path: Vec<&str> = Vec::new();
            for s in joined.split('/') {
                match s {
                    "" | "." => {}
                    ".." => {
                        path.pop();
                    }
                    s => path.push(s),
                }
            }
            out.push(format!("/{}", path.join("/")));
        }
    }
    out
}

fn media(lines: &str) -> String {
    format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n{lines}\n#EXT-X-ENDLIST\n")
}

/// Une playlist hostile : l'oracle voit la sortie dans le texte servi, plus dans la copie, dont les
/// lignes restent aussi nombreuses.
fn stays_inside(lines: &str) -> (String, Vec<Url>) {
    let text = media(lines);
    let rel = safe_rel(&u(AT)).unwrap();
    let rel = rel.to_str().unwrap();
    assert!(
        naive_escape(&text, ROOT, rel).is_some(),
        "l'oracle voit la sortie : {lines:?}"
    );
    let (out, refused) = copied(&text, AT);
    assert_eq!(naive_escape(&out, ROOT, rel), None, "{lines:?} ⇒\n{out}");
    assert_eq!(out.split('\n').count(), text.split('\n').count(), "{out}");
    (out, refused)
}

/// URI relatives dont le chemin remonte plus haut pour le noyau, qui ne compte pas « // », ou à
/// travers un « ? » ou un « # » qu'il ne coupe pas : copiées, sous leur forme simple.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn climbing_relatives_are_simplified() {
    for (uri, simple) in [
        ("v///../../../../../a/b/x.ts", "x.ts"),
        (".//../../x.ts", "../x.ts"),
        ("x.ts#/../../../../../secret.ts", "x.ts"),
        ("x.ts?#/../../../../../secret.ts", "x.ts"),
    ] {
        for lines in [
            format!("#EXTINF:2,\n{uri}"),
            format!("#EXT-X-MAP:URI=\"{uri}\"\n#EXTINF:2,\nok.ts"),
        ] {
            let text = media(&lines);
            let (out, refused) = copied(&text, AT);
            assert_eq!(out, text.replace(uri, simple));
            assert_eq!(refused, []);
        }
    }
    for uri in ["v////../../../../../secret.ts", ".///../../../../secret.ts"] {
        stays_inside(&format!("#EXTINF:2,\n{uri}"));
    }
    stays_inside("#EXTINF:2,\nx.ts#/../../../../../secret.ts");
}

/// Lignes que d'autres lecteurs coupent (CR, NUL) ou prennent pour une URI (« # » derrière un
/// blanc).
#[ma_trace::covers("NET.DL.02")]
#[test]
fn lines_read_otherwise_never_leave() {
    for lines in [
        format!("#note\r{OUT}"),
        format!("#note\0{OUT}"),
        format!("#EXTINF:2,titre\r{OUT}\nok.ts"),
        format!("#EXTINF:2,titre\0{OUT}\nok.ts"),
        format!("#EXTINF:2,\nok.ts\r{OUT}"),
        format!("#EXTINF:2,\nok.ts\0{OUT}"),
        "#note\r/etc/hostname".to_owned(),
        format!("#EXTINF:2,\nok.ts\r#EXT-X-MAP:URI=\"{OUT}\""),
        format!("#EXT-X-MAP:URI=\"{OUT}\r\"\n#EXTINF:2,\nok.ts"),
    ] {
        let (out, refused) = stays_inside(&lines);
        assert!(out.contains(REFUSED_URI), "{lines:?} ⇒\n{out}");
        assert!(!refused.is_empty(), "{lines:?}");
    }
    for blank in [" ", "\t", "\u{b}", "\u{2028}", "\u{a0} "] {
        // Le dossier « #c » peut venir du serveur : il ne compte pas dans la profondeur.
        for l in [
            format!("#c/../{OUT}"),
            format!("#EXT-X-A/../{OUT}"),
            format!("#EXT-X-MAP:URI=\"x/../../{OUT}\""),
        ] {
            let (out, _) = stays_inside(&format!("{blank}{l}\n#EXTINF:2,\nok.ts"));
            assert!(!out.contains(blank), "{out}");
        }
    }
}

/// Attributs que d'autres lecteurs découpent autrement : « \ » qui protège un guillemet, blanc qui
/// finit une valeur, guillemet non fermé.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn attributes_read_otherwise_never_leave() {
    for list in [
        format!("Z=\"x\\\",Y=\",URI=\"{OUT}\""),
        format!("Z=b URI=\"{OUT}\""),
        format!("Z=b\tURI={OUT}"),
        "URI=\".\\./.\\./.\\./.\\./secret.ts\"".to_owned(),
        "URI=\"\\/etc/hostname\"".to_owned(),
        format!("URI=\"{OUT}"),
        format!("URI=\"{OUT}\"x"),
        format!("URI={OUT} x"),
    ] {
        for tag in ["MAP", "KEY:METHOD=AES-128", "MEDIA:TYPE=AUDIO"] {
            let sep = if tag.contains(':') { ',' } else { ':' };
            stays_inside(&format!("#EXT-X-{tag}{sep}{list}\n#EXTINF:2,\nok.ts"));
        }
    }
    // Une URI vue par les deux lecteurs à côté d'un « \ » ailleurs : rien ne change.
    let text = media("#EXT-X-MAP:NAME=\"a\\\\b\",URI=\"i.mp4\"\n#EXTINF:2,\nok.ts");
    assert_eq!(copied(&text, AT), (text, vec![]));
}

/// URI distantes gardées : jamais un protocole qui ouvre un fichier, ni un blanc ou un caractère de
/// contrôle qui cache le schéma.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn remote_addresses_read_alike() {
    let key = |v: &str| media(&format!("#EXT-X-KEY:METHOD=AES-128,URI=\"{v}\""));
    for v in [
        "crypto:/etc/hostname",
        "crypto+file:/etc/hostname",
        "CRYPTO:/etc/hostname",
        "concat:/etc/hostname",
        "pipe:0",
        "skd:x|file:/etc/hostname",
    ] {
        let (out, refused) = copied(&key(v), AT);
        assert_eq!(out, key(REFUSED_URI), "{v}");
        assert_eq!(refused.len(), 1, "{v}");
    }
    for (v, want) in [
        (" http://o.test/a/../k", "http://o.test/k"),
        ("ht\ttp://o.test/a/../k", "http://o.test/k"),
        ("http://o.test/a\t/k", "http://o.test/a/k"),
        ("k\u{b}", "http://h.test/a/b/k"),
    ] {
        assert_eq!(copied(&key(v), AT), (key(want), vec![]), "{v:?}");
    }
    for v in [
        "skd://id",
        "data:text/plain;base64,AA==",
        "HTTPS://o.test/k",
        "com.drm.x://a?b=c&d",
    ] {
        assert_eq!(copied(&key(v), AT), (key(v), vec![]), "{v}");
    }
    // Ligne d'URI hors du plan : le blanc de tête part avec la réécriture.
    let at = u("http://h.test/a/m.m3u8");
    let base = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n";
    let mut room = u64::MAX;
    let none = |_: &Path| None;
    let names = mpd::Names::default();
    for (v, want) in [
        (" http://o.test/v.m3u8", "http://o.test/v.m3u8"),
        ("\u{2028}http://o.test/v.m3u8", "http://o.test/v.m3u8"),
        (" v.m3u8", "http://h.test/a/v.m3u8"),
    ] {
        let r = rewrite_at(
            ManifestKind::Hls,
            &format!("{base}{v}\n"),
            &at,
            &at,
            Some(Planned {
                url_of: &none,
                names: &names,
            }),
            &mut room,
            &AtomicBool::new(false),
        );
        assert_eq!(r.unwrap().text, Some(format!("{base}{want}\n")), "{v:?}");
    }
}

/// « : » dans le 1er morceau d'un relatif, variables `{$x}` : une seule lecture possible.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn colon_and_variables_are_neutral() {
    for (uri, want) in [
        ("10:00:05.ts", "./10:00:05.ts"),
        ("{$d}/x.ts", "%7B$d%7D/x.ts"),
        ("%2e/x.ts", "x.ts"),
        ("c/%2e%2e/x.ts", "x.ts"),
    ] {
        let text = media(&format!("#EXTINF:2,\n{uri}"));
        assert_eq!(copied(&text, AT), (text.replace(uri, want), vec![]));
    }
}

/// Le contrôle final tient seul, pour un texte que la réécriture n'aurait pas vu.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn final_check_stands_alone() {
    let rel = safe_rel(&u(AT)).unwrap();
    let ok = Path::new("h.test/a/b/x.ts");
    for l in [
        "v///../../../../../h.test/a/b/x.ts".to_owned(),
        "x.ts#/../../../../../secret.ts".to_owned(),
        format!("#n\r{OUT}"),
        format!(" #n/../{OUT}"),
        format!("#EXT-X-MAP:Z=b URI=\"{OUT}\""),
        "#EXT-X-KEY:METHOD=AES-128,URI=\"crypto:/etc/hostname\"".to_owned(),
    ] {
        let text = media(&l);
        let r = confined(&text, &rel, [ok].into_iter());
        let out = r.text.unwrap_or(text);
        assert_eq!(naive_escape(&out, ROOT, rel.to_str().unwrap()), None, "{l}");
        assert!(l.starts_with(' ') || out.contains(REFUSED_URI), "{out}");
        // Le texte corrigé passe à son tour, inchangé.
        assert_eq!(confined(&out, &rel, [ok].into_iter()).text, None, "{out}");
    }
}

/// Lectures cachées qui mènent à l'original d'une playlist (`<nom>.orig`), gardé avec le texte du
/// serveur : aucune ne reste, quel que soit le nom désigné.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn hidden_readings_never_reach_a_neighbour() {
    const NAME: &str = "TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"";
    let rel = "h.test/a/b/p.m3u8";
    let served = media(&format!("#EXTINF:2,\n{OUT}"));
    // `.orig` finit au dernier octet que lit `FFmpeg` : le « ~ » qui le suit est perdu.
    let head = format!("#EXT-X-MEDIA:{NAME}");
    let tail = "\",URI=\"v.m3u8.orig";
    let long = "n".repeat(4095 - head.len() - tail.len());
    let forms = |n: &str| {
        [
            format!("#EXT-X-STREAM-INF:BANDWIDTH=2\r{n}"),
            format!("#EXT-X-STREAM-INF:BANDWIDTH=2\0{n}"),
            format!("#EXT-X-MEDIA:{NAME}x\",Z=b URI=\"{n}\""),
            format!("#EXT-X-MEDIA:{NAME}x\\\",Y=\",URI=\"{n}\""),
            format!("#EXT-X-STREAM-INF:BANDWIDTH=2\n #{n}"),
            format!("#EXT-X-STREAM-INF:BANDWIDTH=2\n\u{2028}#{n}"),
        ]
    };
    let mut lines: Vec<(String, &str)> = Vec::new();
    for n in ["v.m3u8.orig", "p.m3u8.orig", "autre.m3u8"] {
        lines.extend(forms(n).map(|l| (l, n)));
    }
    lines.push((format!("{head}{long}{tail}~\""), "v.m3u8.orig"));
    for (l, n) in lines {
        let master = format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nv.m3u8\n{l}\n");
        let blank = l.split_once('\n').map_or(n, |(_, b)| b);
        let neighbours = [format!("h.test/a/b/{n}"), format!("h.test/a/b/{blank}")];
        let reach = |text: &str| {
            let files = [
                (rel, text),
                (&*neighbours[0], &*served),
                (&*neighbours[1], &*served),
            ];
            naive_reach(&files, ROOT, rel)
        };
        assert_eq!(
            reach(&master).as_deref(),
            Some("/home/demo/secret.ts"),
            "{l:?}"
        );
        let (out, _) = copied(&master, AT);
        assert_eq!(reach(&out), None, "{l:?} ⇒\n{out}");
        assert_eq!(naive_escape(&out, ROOT, rel), None, "{l:?} ⇒\n{out}");
        assert_eq!(out.split('\n').count(), master.split('\n').count());
        // Le contrôle final seul.
        let names = ["h.test/a/b/v.m3u8", "h.test/a/b/v.m3u8.orig~"].map(Path::new);
        let c = confined(&master, Path::new(rel), names.into_iter());
        assert_eq!(reach(&c.text.unwrap_or(master)), None, "{l:?}");
    }
}

/// La ligne jugée est celle qui est écrite : une URI au plan mais non écrite, remplacée par le
/// contrôle final, décale la coupe à 4095 octets d'une ligne ; le texte rendu est un point fixe.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn final_check_judges_the_text_it_writes() {
    let rel = "h.test/a/b/p.m3u8";
    let served = media(&format!("#EXTINF:2,\n{OUT}"));
    let names = ["h.test/a/b/v.m3u8", "h.test/a/b/v.m3u8.orig~"].map(Path::new);
    let (mut escapes, mut moving) = (Vec::new(), Vec::new());
    // URI plus courte, aussi longue et plus longue que son remplacement ; blancs en tête.
    for absent in [
        "x",
        "x~0123456789abcdef/y",
        &"d/".repeat(11),
        &"d/".repeat(30),
    ] {
        for (blank, count) in [("", 1), ("  ", 1), ("", 3)] {
            let head = format!("{blank}#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"");
            let gone = format!(",URI=\"{absent}x\"").repeat(count);
            let tail = format!("\"{gone},URI=\"v.m3u8.orig~\"");
            // `total` : longueur de la ligne servie.
            for total in 4000..4200 {
                let long = "n".repeat(total - head.len() - tail.len());
                let text =
                    format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nv.m3u8\n{head}{long}{tail}\n");
                let out = confined(&text, Path::new(rel), names.into_iter())
                    .text
                    .unwrap();
                let files = [(rel, &*out), ("h.test/a/b/v.m3u8.orig", &*served)];
                if naive_reach(&files, ROOT, rel).is_some()
                    || naive_escape(&out, ROOT, rel).is_some()
                {
                    escapes.push((absent.len(), blank, count, total));
                }
                let again = confined(&out, Path::new(rel), names.into_iter());
                if again.text.is_some() {
                    moving.push((absent.len(), blank, count, total));
                }
            }
        }
    }
    assert_eq!(escapes, []);
    assert_eq!(moving, []);
}

/// Chaque passage du contrôle final est décompté de la place permise ; ses refus s'ajoutent à ceux
/// des précédents.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn every_final_pass_is_counted() {
    let head = "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"";
    let tail = "\",URI=\"x~0123456789abcdef/y\",URI=\"v.m3u8.orig~\"";
    let long = "n".repeat(4094 - head.len() - tail.len());
    let text = format!("#EXTM3U\n{head}{long}{tail}\n");
    let run = |mut room: u64| {
        let allowed = Allowed {
            root: Path::new(ROOT),
            rels: std::iter::once(Path::new("h.test/a/b/v.m3u8.orig~")).collect(),
            names: mpd::Names::default(),
            unusable: mpd::Names::default(),
        };
        let r = confine(
            ManifestKind::Hls,
            &text,
            &Path::new(ROOT).join("h.test/a/b/p.m3u8"),
            &allowed,
            &mut room,
            &AtomicBool::new(false),
            &u(AT),
        );
        (r, room)
    };
    let (r, left) = run(1 << 20);
    let r = r.unwrap();
    let out = r.text.unwrap();
    assert_eq!(out, format!("#EXTM3U\n#{REFUSED_URI}\n"));
    assert_eq!(r.refused.len(), 2, "{:?}", r.refused);
    // 1er passage : ligne allongée de 3 octets ; 2e : ligne refusée ; 3e : rien ne change.
    let used = (1 << 20) - left;
    assert_eq!(used, (text.len() + 3 + 2 * out.len()) as u64);
    assert!(run(used).0.is_ok());
    assert!(matches!(
        run(used - 1).0,
        Err(CopyError::ManifestBudget { .. })
    ));
}

/// URI ordinaire au nom réservé : jamais gardée en relatif, à la casse et aux points de fin près.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn reserved_names_are_never_kept() {
    for n in [
        "v.ts.orig",
        "./v.ts%2Eorig",
        "v.ts.orig#f",
        "v.ts.orig?",
        "v.ts.ORIG",
        "v.ts.Part",
        "v.ts.orig.",
        "v.ts.orig%20",
        "../b/v.media-analyzer-origin",
    ] {
        let (out, refused) = copied(&media(&format!("#EXTINF:2,\n{n}")), AT);
        assert_eq!(naive_escape(&out, ROOT, "h.test/a/b/p.m3u8"), None, "{out}");
        assert!(out.contains("~\n") && refused.is_empty(), "{n} ⇒ {out}");
    }
}

/// Playlist ordinaire : inchangée, octet pour octet ; noms à espaces, accents, apostrophes,
/// parenthèses, crochets, « & », BOM et CRLF compris.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn ordinary_playlists_are_untouched() {
    let names = [
        "seg 1.ts",
        "l'été (1).ts",
        "../c/a[1],b=2.ts",
        "./x/../y.ts",
        "Tom & Jerry.ts",
        "a/b;c/d~e!f.ts",
        "日本語/x.ts",
        "z.ts#t=1",
        "a%20b.ts",
    ];
    let mut lines = "#EXT-X-MAP:URI=\"init (é).mp4\"\n# http://h.test/../note\n".to_owned();
    lines.push_str("#EXT-X-KEY:METHOD=AES-128,URI=\"skd://k\",IV=0x01\n");
    for n in names {
        lines.push_str("#EXTINF:2.000,Titre \"a/b\", c/d: e\n");
        lines.push_str(n);
        lines.push('\n');
    }
    let text = media(&lines);
    for t in [
        text.clone(),
        text.replace('\n', "\r\n"),
        format!("\u{feff}{text}"),
        text.replace("seg 1", "  seg 1"),
    ] {
        assert_eq!(copied(&t, AT), (t, vec![]));
    }
    // Jeton signé en requête : nom local distinct, sans refus.
    let (out, refused) = copied(&media("#EXTINF:2,\ns.ts?t=a/b&s=%2F../x=="), AT);
    assert!(out.contains("\ns~") && refused.is_empty(), "{out}");
}

/// Tirage de lignes hostiles : aucune copie ne fait sortir le lecteur naïf.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn random_playlists_stay_inside() {
    const PIECES: &[&str] = &[
        "p.m3u8.orig",
        ".orig",
        "../",
        "..",
        "/",
        "//",
        "./",
        "a",
        "b/",
        "#",
        "?",
        " ",
        "\t",
        "\r",
        "\0",
        "\\",
        "\"",
        ",",
        "URI=",
        "URI=\"",
        "Z=",
        "#EXT-X-MAP:",
        "#EXT-X-KEY:",
        "#EXTINF:2,",
        "\n",
        "\n",
        ":",
        "http://h.test/",
        "crypto:",
        "file:",
        "%2e%2e/",
        "%2f",
        "\u{2028}",
        "\u{feff}",
        "é",
        "&",
        "{$x}",
        "../../../../../",
        "secret.ts",
        "etc",
    ];
    let rel = safe_rel(&u(AT)).unwrap();
    let mut seed = 0x2026_1226_u64;
    let mut draw = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % n as u64).unwrap()
    };
    let mut hostile = 0;
    for _ in 0..20_000 {
        let mut lines = String::from("#EXTINF:2,\n");
        for _ in 0..=draw(9) {
            lines.push_str(PIECES[draw(PIECES.len())]);
        }
        let text = media(&lines);
        hostile += usize::from(naive_escape(&text, ROOT, rel.to_str().unwrap()).is_some());
        let (out, _) = copied(&text, AT);
        let p = naive_escape(&out, ROOT, rel.to_str().unwrap());
        assert_eq!(p, None, "{lines:?} ⇒ {out:?}");
    }
    assert!(hostile > 1000, "{hostile}");
}
