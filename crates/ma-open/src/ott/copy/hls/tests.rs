//! Essais des lectures divergentes d'une playlist copiée (`NET.DL.02`) : lecteur naïf écrit d'après
//! ce que `FFmpeg` 6.1 ouvre (`strace`), copie formée par le plan et le contrôle final réels.

use super::super::names::{LocalName, Media, Names, Role};
use super::super::*;
use super::{Fate, Localized, localize};
use std::cell::RefCell;
use std::collections::BTreeSet;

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
    localized_inside(&text, |_| 0);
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
        localized_inside(&master, |_| 0);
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
                if total % 10 == 0 || (4085..4110).contains(&total) {
                    localized_inside(&text, |_| 0);
                    localized_inside(&text, |_| 1);
                }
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
        "#EXTINF:",
        "#EXT-X-MEDIA:",
        "#EXTALBUMARTURL:",
        "#EXT",
        "2",
        "=",
        "U",
        "RI=",
        "xURI=",
        "\\\"",
        "A=\"\\\",B=\",",
        "+",
        "fi+le:",
        "#EXT-X-STREAM-INF:",
        "A=\"x\"",
        "\u{85}",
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
        // Sort tiré de l'adresse : local, en ligne ou refusé.
        localized_inside(&text, |u| u.as_str().len() % 4);
    }
    assert!(hostile > 1000, "{hostile}");
}

// --- Réécriture en noms fabriqués (M8g, `COPY.PLAY.01`) ---

/// Adresse finale des playlists réécrites.
const BASE: &str = "https://b.invalid/x/y/p.m3u8";

fn local(s: &str) -> LocalName {
    LocalName::parse(s).unwrap()
}

/// Playlist `text` lue en [`BASE`] et rangée en `at` ; `known` : sort de chaque adresse (sans
/// fragment), refusée si elle n'y est pas.
fn localized(text: &str, at: &str, known: &[(&str, Fate)]) -> Localized {
    let fate = |url: &Url| {
        known
            .iter()
            .find(|(k, _)| same_resource(&u(k), url))
            .map_or(Fate::Refused, |(_, f)| f.clone())
    };
    let (mut room, cancel) = (u64::MAX, AtomicBool::new(false));
    localize(text, &u(BASE), &local(at), &fate, &mut room, &cancel).unwrap()
}

/// Réécrit la playlist hostile `text` (`draw` : 1 en ligne, 2 refusé, sinon local) et contrôle la
/// sortie : le lecteur naïf n'y ouvre que des fichiers aux noms donnés, chaque URI que l'un ou
/// l'autre lecteur voit est un de ces noms, une adresse absolue ou [`REFUSED_URI`], et les lignes
/// restent aussi nombreuses.
fn localized_inside(text: &str, draw: impl Fn(&Url) -> usize) {
    let names = RefCell::new((Names::new(), BTreeSet::new()));
    let fate = |url: &Url| match draw(url) {
        1 => Fate::Remote,
        2 => Fate::Refused,
        _ => {
            let (names, given) = &mut *names.borrow_mut();
            let name = names.name("v1", Role::Segment, Media::Ts, url).unwrap();
            given.insert(name.as_str().to_owned());
            Fate::Local(name)
        }
    };
    let (mut room, cancel) = (u64::MAX, AtomicBool::new(false));
    let at = local("v1/index.m3u8");
    let out = localize(text, &u(AT), &at, &fate, &mut room, &cancel).unwrap();
    let given = names.into_inner().1;
    for p in naive_opened(&out.text, ROOT, at.as_str()) {
        let rel = p.strip_prefix(&format!("{ROOT}/"));
        assert!(
            rel.is_some_and(|r| given.contains(r)),
            "{p} : {text:?} ⇒ {:?}",
            out.text
        );
    }
    let strict = out.text.trim_start_matches('\u{feff}').lines();
    let strict = strict.flat_map(|l| {
        uri_spans(l)
            .into_iter()
            .map(|(r, _)| l[r].to_owned())
            .collect::<Vec<_>>()
    });
    // `FFmpeg` perd la fin d'une adresse au-delà de 4095 octets : elle reste en ligne.
    let bare = out.text.trim_start_matches('\u{feff}');
    let others = naive_uris(bare)
        .into_iter()
        .chain(hls_js_uris(bare))
        .chain(vlc_uris(bare));
    for v in strict.chain(others) {
        assert!(
            given.contains(&format!("v1/{v}"))
                || v == REFUSED_URI
                || v.starts_with("http://")
                || v.starts_with("https://")
                // Clé d'un autre schéma (`skd:`…) : dite en ligne.
                || out.kept.iter().any(|r| super::absolute(r) == v),
            "{v:?} : {text:?} ⇒ {:?}",
            out.text
        );
    }
    let ends = |t: &str| t.split('\n').count();
    assert_eq!(ends(&out.text), ends(text), "{:?}", out.text);
}

#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn every_copied_uri_is_a_local_name() {
    let out = localized(
        concat!(
            "#EXTM3U\r\n#EXT-X-MAP:URI=\"https://b.invalid/i%231.mp4\"\r\n",
            "#EXTINF:2,\r\n../a&b/s?x=1#f\r\n#EXT-X-ENDLIST\r\n",
        ),
        "v1/index.m3u8",
        &[
            (
                "https://b.invalid/i%231.mp4",
                Fate::Local(local("v1/init.mp4")),
            ),
            (
                "https://b.invalid/x/a&b/s?x=1",
                Fate::Local(local("v1/seg-00001.m4s")),
            ),
        ],
    );
    assert_eq!(
        out.text,
        concat!(
            "#EXTM3U\r\n#EXT-X-MAP:URI=\"init.mp4\"\r\n",
            "#EXTINF:2,\r\nseg-00001.m4s\r\n#EXT-X-ENDLIST\r\n",
        )
    );
    assert_eq!(
        (out.kept, out.unchosen, out.refused),
        (vec![], vec![], vec![])
    );
}

/// Tout ce qui n'est pas une URI reste, octet pour octet : LF, CRLF, BOM, lignes vides, dernière
/// ligne sans fin. Les blancs qui entourent une URI partent avec elle.
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn lines_and_endings_unchanged() {
    let known = [
        (
            "https://b.invalid/x/y/a.ts",
            Fate::Local(local("v1/seg-00001.ts")),
        ),
        (
            "https://b.invalid/x/y/b.ts",
            Fate::Local(local("v1/seg-00002.ts")),
        ),
    ];
    let text = "#EXTM3U\n\n# note : été\n#EXTINF:2.0,a.ts, \"b\"\na.ts\n\n#EXTINF:2,\nb.ts";
    let want = text
        .replace("\na.ts", "\nseg-00001.ts")
        .replace("\nb.ts", "\nseg-00002.ts");
    for (t, w) in [
        (text.to_owned(), want.clone()),
        (text.replace('\n', "\r\n"), want.replace('\n', "\r\n")),
        (format!("{text}\n"), format!("{want}\n")),
        (format!("\u{feff}{text}"), format!("\u{feff}{want}")),
        (text.replace("\na.ts", "\n \ta.ts \u{a0}"), want.clone()),
    ] {
        assert_eq!(localized(&t, "v1/index.m3u8", &known).text, w);
    }
    // Un blanc hors ASCII seul sur sa ligne y serait une URI pour un autre lecteur.
    let blank = localized("#EXTM3U\n \t\n\u{2028}\n\u{a0} \r\n", "index.m3u8", &[]);
    assert_eq!(blank.text, "#EXTM3U\n \t\n\n\r\n");
    let hidden = "#EXTM3U\n#EXT-X-GAP\r\u{a0}\0\n#EXT-X-GAP\r \u{b}\n";
    let hidden = localized(hidden, "index.m3u8", &[]);
    assert_eq!(hidden.text, "#EXTM3U\n#EXT-X-GAP\n#EXT-X-GAP\n");
    let bare = "#EXTM3U\r\n#EXT-X-ENDLIST";
    assert_eq!(localized(bare, "index.m3u8", &[]).text, bare);
}

/// Clés, données de session, pilotage, intercalaires et indications LL-HLS : adresse absolue, dite
/// une fois, jamais soumise au plan, même quand la même adresse est copiée.
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn keys_steering_interstitials_stay_absolute() {
    let text = concat!(
        "#EXTM3U\n",
        "#EXT-X-CONTENT-STEERING:SERVER-URI=\"/steer?v=1\",PATHWAY-ID=\"P\"\n",
        "#EXT-X-SESSION-DATA:DATA-ID=\"d\",URI=\"d.json\"\n",
        "#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,URI=\"skd://id?a=b&c\"\n",
        "#EXT-X-KEY:METHOD=AES-128,URI=\"../k#1\",IV=0x01\n",
        "#EXT-X-KEY:METHOD=AES-128,URI=\"../k#1\",IV=0x02\n",
        "#EXT-X-KEY:METHOD=AES-128,URI=\"data:text/plain;base64,AA==\"\n",
        "#EXT-X-DATERANGE:ID=\"1\",X-ASSET-URI=\"ad.m3u8\",X-ASSET-LIST=\"HTTPS://ad.invalid/l\"\n",
        "#EXT-X-PART:DURATION=1,URI=\"a.ts\"\n",
        "#EXTINF:2,\na.ts\n",
    );
    let known = [(
        "https://b.invalid/x/y/a.ts",
        Fate::Local(local("v1/seg-00001.ts")),
    )];
    let out = localized(text, "v1/index.m3u8", &known);
    assert_eq!(
        out.text,
        concat!(
            "#EXTM3U\n",
            "#EXT-X-CONTENT-STEERING:SERVER-URI=\"https://b.invalid/steer?v=1\",PATHWAY-ID=\"P\"\n",
            "#EXT-X-SESSION-DATA:DATA-ID=\"d\",URI=\"https://b.invalid/x/y/d.json\"\n",
            "#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,URI=\"skd://id?a=b&c\"\n",
            "#EXT-X-KEY:METHOD=AES-128,URI=\"https://b.invalid/x/k#1\",IV=0x01\n",
            "#EXT-X-KEY:METHOD=AES-128,URI=\"https://b.invalid/x/k#1\",IV=0x02\n",
            "#EXT-X-KEY:METHOD=AES-128,URI=\"data:text/plain;base64,AA==\"\n",
            "#EXT-X-DATERANGE:ID=\"1\",X-ASSET-URI=\"https://b.invalid/x/y/ad.m3u8\",",
            "X-ASSET-LIST=\"https://ad.invalid/l\"\n",
            "#EXT-X-PART:DURATION=1,URI=\"https://b.invalid/x/y/a.ts\"\n",
            "#EXTINF:2,\nseg-00001.ts\n",
        )
    );
    let kept: Vec<&str> = out.kept.iter().map(Url::as_str).collect();
    assert_eq!(
        kept,
        [
            "https://b.invalid/steer?v=1",
            "https://b.invalid/x/y/d.json",
            "skd://id?a=b&c",
            "https://b.invalid/x/k#1",
            "data:text/plain;base64,AA==",
            "https://b.invalid/x/y/ad.m3u8",
            "https://ad.invalid/l",
            "https://b.invalid/x/y/a.ts",
        ]
    );
    assert_eq!((out.unchosen, out.refused), (vec![], vec![]));
}

/// Clés et variantes non choisies : deux listes, sans doublon au fragment près ; une adresse citée
/// des deux façons est dans les deux.
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn keys_and_unchosen_variants_are_told_apart() {
    let text = concat!(
        "#EXTM3U\n#EXT-X-SESSION-KEY:METHOD=AES-128,URI=\"a#1\"\n",
        "#EXT-X-SESSION-KEY:METHOD=AES-128,URI=\"a#2\"\n",
        "#EXT-X-STREAM-INF:BANDWIDTH=1\na#3\n#EXT-X-STREAM-INF:BANDWIDTH=2\nb\n",
        "#EXT-X-STREAM-INF:BANDWIDTH=3\nb#1\n",
    );
    let known = [
        ("https://b.invalid/x/y/a", Fate::Remote),
        ("https://b.invalid/x/y/b", Fate::Remote),
    ];
    let out = localized(text, "master.m3u8", &known);
    assert_eq!(out.kept, [u("https://b.invalid/x/y/a#1")]);
    let unchosen = ["https://b.invalid/x/y/a#3", "https://b.invalid/x/y/b"];
    assert_eq!(out.unchosen, unchosen.map(u));
}

/// Valeur sans guillemets : une virgule la finirait, et VLC y saute des caractères. Toujours écrite
/// entre guillemets, refus compris.
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn uri_values_are_always_quoted() {
    let text = concat!(
        "#EXTM3U\n#EXT-X-KEY:URI=k,METHOD=AES-128\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n",
        "#EXT-X-KEY:METHOD=AES-128,URI=file:///k\n#EXT-X-KEY:METHOD=AES-128,URI=fi+le:///k\n",
        "#EXT-X-MAP:URI=i.mp4\n",
    );
    let (mut room, cancel) = (u64::MAX, AtomicBool::new(false));
    let (base, at) = (u("https://b.invalid/x,y/p.m3u8"), local("v1/index.m3u8"));
    let fate = |_: &Url| Fate::Local(local("v1/init.mp4"));
    let out = localize(text, &base, &at, &fate, &mut room, &cancel).unwrap();
    assert_eq!(
        out.text,
        format!(
            concat!(
                "#EXTM3U\n#EXT-X-KEY:URI=\"https://b.invalid/x,y/k\",METHOD=AES-128\n",
                "#EXT-X-KEY:METHOD=AES-128,URI=\"https://b.invalid/x,y/k\"\n",
                "#EXT-X-KEY:METHOD=AES-128,URI=\"{}\"\n",
                "#EXT-X-KEY:METHOD=AES-128,URI=\"fi+le:///k\"\n",
                "#EXT-X-MAP:URI=\"init.mp4\"\n",
            ),
            REFUSED_URI
        )
    );
    let kept = ["https://b.invalid/x,y/k", "fi+le:///k"];
    assert_eq!(
        (out.kept, out.refused),
        (kept.map(u).to_vec(), vec![u("file:///k")])
    );
}

/// `EXT-X-STREAM-INF` sans adresse jusqu'à la fin : `hls.js` prendrait le dernier caractère du texte
/// pour elle. La balise, sans effet, et les commentaires qui la suivent deviennent « # ».
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn dangling_variant_reads_no_comment() {
    let inf = "#EXT-X-STREAM-INF:BANDWIDTH=1";
    let known = [(
        "https://b.invalid/x/y/v",
        Fate::Local(local("v1/index.m3u8")),
    )];
    for (tail, want) in [
        (format!("{inf}\n# a/\n"), "#\n#\n".to_owned()),
        (
            format!("{inf}\n\n# a\n{inf}\n#EXT-X-VERSION:3"),
            "#\n\n#\n#\n#EXT-X-VERSION:3".to_owned(),
        ),
        (
            format!("# a\n{inf}\n# b\nv\n# c\n"),
            format!("# a\n{inf}\n# b\nv1/index.m3u8\n# c\n"),
        ),
    ] {
        let out = localized(&format!("#EXTM3U\n{inf}\nv\n{tail}"), "master.m3u8", &known);
        assert_eq!(out.text, format!("#EXTM3U\n{inf}\nv1/index.m3u8\n{want}"));
        assert_eq!(out.refused, []);
    }
}

/// Lignes que `hls.js` ou VLC lisent autrement que nous : aucune ne garde d'adresse du serveur. Un
/// commentaire ou une balise d'ornement disparaît sans être dit absent ; une balise ambiguë qui cite
/// une ressource est refusée.
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn unchanged_lines_name_nothing_for_other_players() {
    let refused = format!("#{REFUSED_URI}");
    for (line, want) in [
        ("#EXTINF:file:///etc/passwd", "#EXTINF:0,"),
        ("#EXTINF:2 ../../secret.ts", "#EXTINF:2,"),
        ("#EXTINF:5.,t", "#EXTINF:5,"),
        ("#EXTINF:-1 tvg-logo=\"file:///x\",Nom", "#EXTINF:0,"),
        ("#EXTINF:2 ,Titre", "#EXTINF:2,Titre"),
        ("#EXTINF", "#EXTINF:0"),
        (
            "#EXTINF:2,t\u{2028}../../secret.ts",
            "#EXTINF:2,t ../../secret.ts",
        ),
        ("#EXTINF:2.5,un titre", "#EXTINF:2.5,un titre"),
        ("#EXTINF:2", "#EXTINF:2"),
        ("#n\u{2028}../../secret.ts", "#n ../../secret.ts"),
        ("#n\u{85}../../secret.ts", "#n ../../secret.ts"),
        ("# c #EXT-X-MEDIA:TYPE=AUDIO,URI=\"file:///etc/x\"", "#"),
        ("# EXTVLCOPT:input-slave=file:///x", "#"),
        ("##extalbumarturl:file:///x", "#"),
        ("#EXTALBUMARTURL:file:///x", "#"),
        ("#EXT-X-PREFETCH:../../secret.ts", "#"),
        ("#EXTM3U url-tvg=\"file:///x\"", "#EXTM3U"),
        (
            "#EXT-X-SESSION-DATA:DATA-ID=\"#EXT-X-MEDIA:URI=../x\"",
            "#EXT-X-SESSION-DATA:DATA-ID=\"_EXT-X-MEDIA:URI=../x\"",
        ),
        ("# une note", "# une note"),
        ("#n\r../../secret.ts", "#"),
        ("#EXTINF:2,t\r../../secret.ts", "#EXTINF:2,"),
    ] {
        let out = localized(&format!("#EXTM3U\n{line}\n"), "index.m3u8", &[]);
        assert_eq!(out.text, format!("#EXTM3U\n{want}\n"), "{line:?}");
        assert_eq!(out.refused, [], "{line:?}");
    }
    for line in [
        "#EXT-X-MAP:A=\"x,URI=../../secret.mp4",
        "#EXT-X-MAP:xURI=\"file:///etc/passwd\"",
        "#EXT-X-MAP:\u{feff}URI=\"file:///etc/passwd\"",
        "#EXT-X-MAP:URI= ../../secret.mp4",
        "#EXT-X-MAP:A=\"\\\",B=\",xURI=../../secret.mp4,C=\"",
        "#EXT-X-MAP:NAME=\"a\\\\b\",URI=\"i.mp4\"",
        "#EXT-X-MAP:U,RI=\"file:///etc/passwd\"",
        "#EXT-X-MAP:A= \"x,URI=../../secret.mp4\"",
        "#EXT-X-MAP:A=\"x\"U,RI=../../secret.mp4",
        "#EXT-X-DATERANGE:ID=\"1\",aX-ASSET-LIST=\"file:///x\"",
        "#EXT-X-STREAM-INF:BANDWIDTH=1,NAME=\"x",
    ] {
        let known = [(
            "https://b.invalid/x/y/v",
            Fate::Local(local("v1/index.m3u8")),
        )];
        let out = localized(&format!("#EXTM3U\n{line}\nv\n"), "index.m3u8", &known);
        let want = format!("#EXTM3U\n{refused}\nv1/index.m3u8\n");
        assert_eq!(out.text, want, "{line:?}");
        assert_eq!(out.refused.len(), 1, "{line:?}");
    }
    // Dernière ligne sans fin : `hls.js` y prend le titre pour une adresse.
    let out = localized("#EXTM3U\n#EXTINF:2,t ../../secret.ts", "index.m3u8", &[]);
    assert_eq!(out.text, "#EXTM3U\n#EXTINF:2");
    // Fragment d'une adresse en ligne.
    let out = localized(
        "#EXTM3U\nv#EXT-X-MEDIA:URI=../x\n",
        "index.m3u8",
        &[("https://b.invalid/x/y/v", Fate::Remote)],
    );
    assert_eq!(
        out.text,
        "#EXTM3U\nhttps://b.invalid/x/y/v#%45XT-X-MEDIA:URI=../x\n"
    );
}

/// Adresses que `hls.js` 1.6 lit dans `text`, comme playlist maître ou média : ses expressions
/// cherchent partout dans le texte, « . » y finit aussi à U+2028 et U+2029, et un `EXTINF` mal formé
/// laisse la suite de sa ligne lue comme une adresse.
fn hls_js_uris(text: &str) -> Vec<String> {
    let eol = |c: char| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}');
    let blank = |c: char| c.is_whitespace() && c != '\u{85}' || c == '\u{feff}';
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some(inf) = rest.strip_prefix("#EXTINF:") {
            let digits =
                |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            rest = inf.trim_start_matches(blank);
            rest = &rest[digits(rest)..];
            if let Some(frac) = rest.strip_prefix('.').filter(|f| digits(f) > 0) {
                rest = &frac[digits(frac)..];
            }
            if let Some(title) = rest.strip_prefix(',') {
                if let Some(end) = title.find(eol) {
                    rest = title[end..].trim_start_matches(blank);
                } else if let Some((_, after)) = title.rsplit_once(blank) {
                    rest = after;
                }
            }
        } else if c == '#' {
            rest = &rest[rest.find(eol).unwrap_or(rest.len())..];
        } else if blank(c) && c != ' ' {
            rest = &rest[c.len_utf8()..];
        } else {
            let uri = rest.trim_start_matches(' ');
            let end = uri.find(['\n', '\r']).unwrap_or(uri.len());
            if !uri.starts_with(blank) && end > 0 {
                out.push(uri[..end].to_owned());
                rest = &uri[end..];
            } else {
                rest = uri;
            }
        }
    }
    // Sans adresse après elle, l'expression recule jusqu'au dernier caractère du texte.
    for (at, _) in text.match_indices("#EXT-X-STREAM-INF:") {
        let mut lines = text[at..].split(['\n', '\r']).filter(|l| !l.is_empty());
        if lines.clone().skip(1).all(|l| l.starts_with('#')) {
            out.extend(
                lines
                    .next_back()
                    .and_then(|l| l.chars().last())
                    .map(String::from),
            );
        }
    }
    for (at, _) in text.match_indices("#EXT-X-") {
        let line = &text[at..];
        let line = &line[..line.find(eol).unwrap_or(line.len())];
        let mut list = line.split_once(':').map_or("", |(_, l)| l);
        // `/(.+?)=(".*?"|.*?)(?:,|$)/g`
        while let Some(eq) = list.char_indices().skip(1).find(|(_, c)| *c == '=') {
            let (name, value) = (&list[..eq.0], &list[eq.0 + 1..]);
            let quoted = value.strip_prefix('"').and_then(|q| {
                let mut ends = q.match_indices('"').map(|(i, _)| i);
                ends.find(|i| matches!(q.as_bytes().get(i + 1), None | Some(b',')))
            });
            let (v, end) = if let Some(i) = quoted {
                (&value[1..=i], i + 2)
            } else {
                let end = value.find(',').unwrap_or(value.len());
                (&value[..end], end)
            };
            if URI_NAMES.contains(&name.trim_matches(blank)) && !v.is_empty() {
                out.push(v.to_owned());
            }
            list = value.get(end + 1..).unwrap_or("");
        }
    }
    out
}

const URI_NAMES: [&str; 4] = ["URI", "SERVER-URI", "X-ASSET-URI", "X-ASSET-LIST"];

/// Attributs de `field`, transcrits de `AttributesTag::parseAttributes` (VLC 3.0.21), octet par octet :
/// d'un nom, seuls A-Z et « - » restent ; « \ » n'agit qu'entre guillemets et protège l'octet suivant ;
/// hors guillemets, les octets hors de « - » à « z » sont sautés. Valeurs comme `quotedString` les rend.
fn vlc_attributes(field: &str) -> Vec<(String, String)> {
    let mut bytes = field.bytes().peekable();
    let mut out = Vec::new();
    while bytes.peek().is_some() {
        let mut name = String::new();
        for c in bytes.by_ref() {
            match c {
                b'A'..=b'Z' | b'-' => name.push(char::from(c)),
                b'=' => break,
                _ => {}
            }
        }
        let (mut value, mut quoted) = (Vec::new(), false);
        while let Some(c) = bytes.next() {
            match c {
                b'\\' if quoted => value.extend(bytes.next()),
                b',' if !quoted => break,
                b'"' => {
                    quoted = !quoted;
                    value.push(c);
                    if !quoted {
                        break;
                    }
                }
                _ if !quoted && !(b'-'..=b'z').contains(&c) => {}
                _ => value.push(c),
            }
        }
        if value.first() == Some(&b'"') {
            value.remove(0);
            value.pop();
        }
        out.push((name, String::from_utf8_lossy(&value).into_owned()));
    }
    out
}

/// Lecteur VLC de l'essai, contre les sorties de son code compilé.
#[test]
fn vlc_reader_is_faithful() {
    let read = |s: &str| {
        let all = vlc_attributes(s).into_iter();
        all.filter(|(n, _)| n == "URI")
            .map(|(_, v)| v)
            .collect::<Vec<_>>()
    };
    let hidden = "A=\"\\\",B=\",xURI=../../secret.mp4,C=\"";
    assert_eq!(read(hidden), ["../../secret.mp4"]);
    assert_eq!(
        read("METHOD=AES-128,URI=fi+le:///etc/passwd"),
        ["file:///etc/passwd"]
    );
    assert_eq!(
        read("URI=https://b.invalid/x%2Cy/k"),
        ["https://b.invalid/x2Cy/k"]
    );
    assert_eq!(read("URI=\"init.mp4\""), ["init.mp4"]);
}

/// Adresses que VLC lit dans `text`, comme playlist HLS ([`vlc_attributes`]) ou M3U simple (`m3u.c`) :
/// là, une directive suit « # », même après des blancs et sans casse.
fn vlc_uris(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with("#EXT-X-") {
            let list = line.split_once(':').map_or("", |(_, l)| l);
            let named = |(n, _): &(String, String)| URI_NAMES.contains(&&**n);
            let found = vlc_attributes(list).into_iter().filter(named);
            out.extend(found.map(|(_, v)| v).filter(|v| !v.is_empty()));
        } else if line.starts_with('#') {
            let directive = line
                .trim_start_matches([' ', '\t', '#'])
                .to_ascii_uppercase();
            if directive.starts_with("EXT")
                && !directive.starts_with("EXTINF:")
                && directive != "EXTM3U"
                && let Some((_, v)) = directive.split_once(':')
            {
                out.push(v.to_owned());
            }
        }
    }
    out
}

#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn unchosen_variant_is_absolute() {
    let text = concat!(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nlow/p.m3u8\n",
        "#EXT-X-STREAM-INF:BANDWIDTH=2\n/high.m3u8?t=\"a\\b\"\n",
        "#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=1,URI=\"i.m3u8\"\n",
    );
    let known = [
        (
            "https://b.invalid/x/y/low/p.m3u8",
            Fate::Local(local("v1/index.m3u8")),
        ),
        ("https://b.invalid/high.m3u8?t=\"a\\b\"", Fate::Remote),
        ("https://b.invalid/x/y/i.m3u8", Fate::Remote),
    ];
    let out = localized(text, "master.m3u8", &known);
    assert_eq!(
        out.text,
        concat!(
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nv1/index.m3u8\n",
            "#EXT-X-STREAM-INF:BANDWIDTH=2\nhttps://b.invalid/high.m3u8?t=%22a%5Cb%22\n",
            "#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=1,URI=\"https://b.invalid/x/y/i.m3u8\"\n",
        )
    );
    // L'adresse dite est celle du serveur, que l'application demanderait.
    assert_eq!(out.unchosen, [u(known[1].0), u(known[2].0)]);
    assert_eq!((out.kept, out.refused), (vec![], vec![]));
}

/// Fichier local, protocole qui en ouvre un, schéma autre que `http(s)` pour une ressource copiée,
/// adresse trop longue ou refusée par le plan : refusée, quoi que dise le plan de son sort.
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn file_uri_is_refused() {
    let run = |text: &str, fate: Fate| {
        let (mut room, cancel) = (u64::MAX, AtomicBool::new(false));
        let at = local("v1/index.m3u8");
        localize(text, &u(BASE), &at, &|_| fate.clone(), &mut room, &cancel).unwrap()
    };
    let taken = Fate::Local(local("v1/seg-00001.ts"));
    for v in [
        "file:///etc/passwd",
        "FILE:/x",
        "crypto:/etc/hostname",
        "data:,x",
        "skd://k",
    ] {
        for fate in [&taken, &Fate::Remote] {
            let line = |v: &str| media(&format!("#EXT-X-MAP:URI=\"{v}\"\n#EXTINF:2,\n{v}"));
            let out = run(&line(v), fate.clone());
            assert_eq!(out.text, line(REFUSED_URI), "{v}");
            assert_eq!(
                (out.kept.len() + out.unchosen.len(), out.refused.len()),
                (0, 2),
                "{v}"
            );
        }
    }
    let key = |v: &str| media(&format!("#EXT-X-KEY:METHOD=AES-128,URI=\"{v}\""));
    for v in [
        "file:///k",
        "crypto:/k",
        "c:/k",
        "C:/k",
        "v4l2:///dev/video0",
        "dvd:///dev/sr0",
        "cdda:///dev/sr0",
        "zip:///x.zip",
        "skd:x|file:/k",
        "https://b.invalid/?u=file:/k",
    ] {
        let out = run(&key(v), taken.clone());
        assert_eq!(out.text, key(REFUSED_URI), "{v}");
        assert_eq!(
            (out.kept.len() + out.unchosen.len(), out.refused.len()),
            (0, 1),
            "{v}"
        );
    }
    // Trop longue, écrite ou résolue (`é` : un caractère, six octets).
    for v in ["a".repeat(MAX_URI_BYTES + 1), "é".repeat(MAX_URI_BYTES / 4)] {
        let out = run(&media(&format!("#EXTINF:2,\n{v}")), taken.clone());
        assert_eq!(out.text, media(&format!("#EXTINF:2,\n{REFUSED_URI}")));
        assert_eq!(
            (out.kept.len() + out.unchosen.len(), out.refused.len()),
            (0, 1)
        );
    }
    let out = run(&media("#EXTINF:2,\na.ts"), Fate::Refused);
    assert_eq!(out.text, media(&format!("#EXTINF:2,\n{REFUSED_URI}")));
    assert_eq!(out.refused, [u("https://b.invalid/x/y/a.ts")]);
}

/// Segment déclaré absent : son nom local, comme les autres ; le fichier manquera.
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn gap_segment_has_a_local_name() {
    let known = [(
        "https://b.invalid/x/y/g.ts",
        Fate::Local(local("v1/seg-00007.ts")),
    )];
    let out = localized(
        &media("#EXT-X-GAP\n#EXTINF:2,\ng.ts"),
        "v1/index.m3u8",
        &known,
    );
    assert_eq!(out.text, media("#EXT-X-GAP\n#EXTINF:2,\nseg-00007.ts"));
}

/// Une ressource rangée avec une autre playlist (G2), ou une playlist vue de la racine.
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn shared_audio_goes_through_parent() {
    let known = [(
        "https://b.invalid/x/y/a.aac",
        Fate::Local(local("a1/seg-00001.aac")),
    )];
    for (at, want) in [
        ("v2/index.m3u8", "../a1/seg-00001.aac"),
        ("a1/index.m3u8", "seg-00001.aac"),
        ("index.m3u8", "a1/seg-00001.aac"),
    ] {
        let out = localized(&media("#EXTINF:2,\na.aac"), at, &known);
        assert_eq!(out.text, media(&format!("#EXTINF:2,\n{want}")));
    }
}

/// La place permise compte chaque passage ; l'annulation est vue ; trop d'URI sur une ligne : hors
/// du budget.
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn bounded_and_cancellable() {
    let at = local("v1/index.m3u8");
    let run = |text: &str, mut room: u64, stop: bool| {
        let fate = |_: &Url| Fate::Remote;
        localize(
            text,
            &u(BASE),
            &at,
            &fate,
            &mut room,
            &AtomicBool::new(stop),
        )
        .map(|o| (o.text, room))
    };
    let text = media("#EXTINF:2,\na.ts");
    let (out, left) = run(&text, 1 << 20, false).unwrap();
    let used = (1 << 20) - left;
    assert_eq!(used, 2 * out.len() as u64);
    assert!(run(&text, used, false).is_ok());
    let over = |r| matches!(r, Err(CopyError::ManifestBudget { .. }));
    assert!(over(run(&text, used - 1, false)));
    let many = format!("#EXT-X-KEY:{}", "URI=\"k\",".repeat(MAX_URI_SPANS + 1));
    assert!(over(run(&media(&many), 1 << 20, false)));
    let long = media(&"#EXTINF:2,\na.ts\n".repeat(1024));
    assert!(matches!(
        run(&long, 1 << 20, true),
        Err(CopyError::Net(e)) if e.kind == NetErrorKind::Cancelled
    ));
}

/// Playlists du corpus : rien n'est refusé, et seules leurs URI changent.
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn corpus_playlists_lose_nothing() {
    let (mut dirs, mut n) = (vec![ma_testkit::corpus_dir()], 0);
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
                continue;
            }
            if p.extension().is_none_or(|x| x != "m3u8") {
                continue;
            }
            n += 1;
            let text = std::fs::read_to_string(&p).unwrap();
            let name = local("v1/seg-00001.ts");
            let (mut room, cancel) = (u64::MAX, AtomicBool::new(false));
            let fate = |_: &Url| Fate::Local(name.clone());
            let at = local("v1/index.m3u8");
            let out = localize(&text, &u(BASE), &at, &fate, &mut room, &cancel).unwrap();
            assert_eq!(out.refused, [], "{}", p.display());
            for (a, b) in text.split('\n').zip(out.text.split('\n')) {
                assert!(
                    a == b || !a.starts_with('#') || a.contains("URI="),
                    "{} : {a:?} ⇒ {b:?}",
                    p.display()
                );
            }
        }
    }
    assert!(n >= 10, "{n}");
}
