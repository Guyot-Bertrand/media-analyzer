//! Une copie locale lue par `FFmpeg` seul (M8g, `COPY.PLAY.01`, `COPY.NAME.01`) : tout fichier ouvert ou essayé et
//! toute adresse contactée sont relevés par `strace`. Serveur de test local ; `ffmpeg` et `strace` requis.

#[path = "common/copying.rs"]
mod copying;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use copying::{client, copy, table, walk};
use ma_open::ott::RepRef;
use ma_open::ott::copy::names::{LocalName, Names};
use ma_open::ott::copy::table::{Entry, TABLE};
use ma_open::ott::copy::{CopyChoice, CopyOutcome, CopyPlan, DashCopyChoice, plan_dash, plan_hls};
use ma_testkit::http::TestServer;
use ma_testkit::{Trace, corpus_file, ffmpeg_trace, ffmpeg_trace_with};
use ma_trace::covers;
use tempfile::TempDir;
use url::Url;

/// Une lecture dure moins d'une seconde ; celle d'un direct HLS en ligne, une quinzaine : `FFmpeg` en attend
/// la suite.
const LIMIT: Duration = Duration::from_secs(60);

/// Les deux directs HLS à la fin : pris d'abord.
const MANIFESTS: [&str; 15] = [
    "hls_ts_ref",
    "hls_cmaf",
    "dash_template_number",
    "dash_template_time",
    "dash_timeline_number",
    "dash_single_file",
    "dash_list",
    "dash_events",
    "dash_faults",
    "dash_ts",
    "dash_multiperiod",
    "dash_protected",
    "dash_dynamic",
    "hls_ts_faults",
    "hls_ts_window",
];

/// Images et trames de `manifest`, et ce que `FFmpeg` a touché. D'un MPD en direct en ligne, il attend la
/// suite sans fin : une seconde de chaque flux suffit.
fn read_by_ffmpeg(name: &str, manifest: &Path) -> Trace {
    let online = manifest.starts_with("http:");
    let limits: &[&str] = if name == "dash_dynamic" && online {
        &["-t", "1"]
    } else {
        &[]
    };
    ffmpeg_trace_with(manifest, limits, LIMIT).unwrap_or_else(|e| panic!("{name} : {e:#}"))
}

fn plan(url: &Url, hls: &CopyChoice, dash: &DashCopyChoice) -> CopyPlan {
    let no = AtomicBool::new(false);
    if Path::new(url.path())
        .extension()
        .is_some_and(|e| e == "mpd")
    {
        plan_dash(&client(), url, dash, Names::new(), &no).expect("plan")
    } else {
        plan_hls(&client(), url, hls, Names::new(), true, &no).expect("plan")
    }
}

fn everything(url: &Url) -> CopyPlan {
    let hls = CopyChoice {
        variants: None,
        audio: true,
        iframe: true,
    };
    let dash = DashCopyChoice {
        reps: None,
        audio: true,
        text: true,
        images: true,
    };
    plan(url, &hls, &dash)
}

/// `<tmp>/a/b/<copie>`, des témoins aux noms du serveur à chaque étage au-dessus d'elle.
struct Copied {
    tmp: TempDir,
    out: CopyOutcome,
}

impl Copied {
    /// `served` : dossier du serveur.
    fn new(plan: &CopyPlan, served: &Path) -> Copied {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("a/b");
        std::fs::create_dir_all(&dest).unwrap();
        for file in walk(served) {
            for level in ["", "a", "a/b"] {
                let witness = tmp.path().join(level).join(&file);
                std::fs::create_dir_all(witness.parent().unwrap()).unwrap();
                std::fs::write(witness, "temoin").unwrap();
            }
        }
        let before = beside(tmp.path(), None);
        let out = copy(plan, &dest);
        // Rien d'écrit hors de la copie : ni témoin changé, ni fichier de plus.
        assert_eq!(beside(tmp.path(), Some(&out.folder)), before);
        Copied { tmp, out }
    }

    /// Lue par `FFmpeg` : rien d'ouvert ni d'essayé hors d'elle, sous le dossier de l'essai.
    fn read(&self, name: &str) -> Trace {
        let t = read_by_ffmpeg(name, &self.out.manifest);
        let root = self.tmp.path().canonicalize().unwrap();
        for root in [root.as_path(), self.tmp.path()] {
            let out = t.outside(root, &self.out.folder);
            assert!(out.is_empty(), "{name} : hors de la copie : {out:?}");
        }
        t
    }
}

/// Dossiers et fichiers de `root` hors du dossier `copy`, avec le contenu de ces derniers.
fn beside(root: &Path, copy: Option<&Path>) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let copy = copy.map(|c| c.canonicalize().unwrap());
    let mut out = BTreeMap::new();
    let mut next = vec![root.canonicalize().unwrap()];
    while let Some(dir) = next.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let path = e.path();
            if copy.as_ref() == Some(&path) {
                continue;
            }
            let folder = e.file_type().unwrap().is_dir();
            out.insert(
                path.clone(),
                (!folder).then(|| std::fs::read(&path).unwrap()),
            );
            next.extend(folder.then_some(path));
        }
    }
    out
}

/// Lance `check` sur chaque élément de `all`, par quatre fils.
fn each<T: Send>(all: Vec<T>, check: impl Fn(T) + Sync) {
    let left = Mutex::new(all);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                loop {
                    let next = left.lock().unwrap().pop();
                    let Some(one) = next else { return };
                    check(one);
                }
            });
        }
    });
}

/// Manifeste du corpus et son serveur.
fn served(name: &str) -> (TestServer, Url, PathBuf) {
    let master = corpus_file(name);
    let dir = master.parent().unwrap().to_owned();
    let server = TestServer::start(dir.clone());
    let url = server.url(master.file_name().unwrap().to_str().unwrap());
    (server, url, dir)
}

/// Chaque manifeste du corpus, copié en entier : `FFmpeg` y lit les mêmes images qu'en ligne, sans rien
/// ouvrir ni essayer hors de la copie, et sans réseau.
#[covers("COPY.PLAY.01")]
#[test]
fn ffmpeg_reads_only_the_copy() {
    each(MANIFESTS.to_vec(), |name| {
        let (server, url, dir) = served(name);
        let copy = Copied::new(&everything(&url), &dir);
        let before = server.requests().len();
        // Ensemble : `FFmpeg` attend 15 s la suite d'un direct, de part et d'autre.
        let (online, local) = std::thread::scope(|s| {
            let online = s.spawn(|| read_by_ffmpeg(name, Path::new(url.as_str())));
            let local = copy.read(name);
            (online.join().unwrap(), local)
        });
        assert!(!online.connected.is_empty(), "{name} : trace sans réseau");
        assert_eq!(local.connected, [], "{name}");
        let asked = server.requests().split_off(before);
        let folder = copy.out.folder.canonicalize().unwrap();
        if everything(&url).live {
            // La copie est finie : elle se lit du premier segment, sans rien attendre.
            assert!(local.frames > online.frames, "{name} : {}", local.frames);
            return;
        }
        assert_eq!(local.frames, online.frames, "{name}");
        // Et par les mêmes fichiers : il en laisse (seconde Period), en ligne comme ici.
        let mut used = 0;
        for e in table(&copy.out.folder).entries {
            let Entry::Copied {
                local: file, url, ..
            } = e
            else {
                continue;
            };
            let here = local.opened.contains(&folder.join(file.as_str()));
            let there = asked.iter().any(|r| r.1 == url.path());
            assert_eq!(here, there, "{name} : {file:?}, {url}");
            used += usize::from(here);
        }
        assert!(used >= 2, "{name} : {used} fichiers lus");
        // `FFmpeg` n'en décode aucune image, en ligne non plus : l'un est chiffré, l'autre du DASH en TS.
        let none = ["dash_protected", "dash_ts"].contains(&name);
        assert_eq!(local.frames == 0, none, "{name}");
    });
}

/// Témoin de la méthode : une copie qui désigne un fichier voisin est prise en faute, même absent.
#[test]
fn an_escape_is_seen() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("copie");
    std::fs::create_dir(&folder).unwrap();
    let list = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\n../v0/seg0.ts\n#EXTINF:2,\n../absent.ts\n#EXT-X-ENDLIST\n";
    std::fs::write(folder.join("index.m3u8"), list).unwrap();
    twin(corpus_file("hls_ts_ref").parent().unwrap(), dir.path());
    let t = read_by_ffmpeg("témoin", &folder.join("index.m3u8"));
    let out = t.outside(dir.path(), &folder);
    for name in ["v0/seg0.ts", "absent.ts"] {
        assert!(out.contains(&dir.path().join(name).as_path()), "{out:?}");
    }
}

/// Copie `plan`, arrête `server`, et la lit par `FFmpeg` : aucune connexion, aucun fichier hors d'elle.
/// Rend la copie, les fichiers copiés que `FFmpeg` n'a pas ouverts, et les images qu'il a lues.
fn read_without_server(
    name: &str,
    plan: &CopyPlan,
    server: TestServer,
    dir: &Path,
) -> (Copied, Vec<String>, u64) {
    let copy = Copied::new(plan, dir);
    drop(server);
    assert_eq!(copy.out.missing.len(), 0, "{name}");
    let t = copy.read(name);
    assert_eq!(t.connected, [], "{name}");
    assert!(t.frames > 0, "{name}");
    let folder = copy.out.folder.canonicalize().unwrap();
    let left = table(&copy.out.folder).entries.into_iter();
    let left = left.filter_map(|e| match e {
        Entry::Copied { local, .. } => Some(local.as_str().to_owned()),
        _ => None,
    });
    let left = left.filter(|f| !t.opened.contains(&folder.join(f)));
    let left = left.collect();
    (copy, left, t.frames)
}

/// Une partie du contenu, serveur en marche puis arrêté : `FFmpeg` ne contacte personne, en HLS comme en
/// DASH, dont le MPD ne cite plus ce qui n'est pas copié. Une Period sans rien de choisi disparaît.
#[covers("COPY.PLAY.01")]
#[test]
fn a_partial_copy_contacts_nobody() {
    let (server, url, dir) = served("hls_ts_ref");
    let first = CopyChoice {
        variants: Some(vec![0]),
        ..CopyChoice::default()
    };
    let p = plan(&url, &first, &DashCopyChoice::default());
    let t = Copied::new(&p, &dir).read("hls_ts_ref");
    assert_eq!(t.connected, []);
    let alone = server.url("v0/index.m3u8");
    let alone = ffmpeg_trace(Path::new(alone.as_str()), LIMIT).unwrap();
    assert!(alone.frames > 0);
    assert_eq!(t.frames, alone.frames);

    let at = |period, set, rep| RepRef { period, set, rep };
    let some = [
        ("dash_template_number", vec![at(0, 0, 0)]),
        ("dash_template_number", vec![at(0, 1, 0)]),
        ("dash_template_time", vec![at(0, 0, 1), at(0, 1, 0)]),
        ("dash_timeline_number", vec![at(0, 0, 1)]),
        ("dash_single_file", vec![at(0, 0, 1)]),
        ("dash_list", vec![at(0, 0, 1)]),
        ("dash_multiperiod", vec![at(0, 0, 0)]),
        ("dash_multiperiod", vec![at(1, 0, 0), at(1, 1, 0)]),
    ];
    each(some.to_vec(), |(name, reps)| {
        let (server, url, dir) = served(name);
        let choice = DashCopyChoice {
            reps: Some(reps.clone()),
            ..DashCopyChoice::default()
        };
        let p = plan(&url, &CopyChoice::default(), &choice);
        let (copy, left, _) = read_without_server(name, &p, server, &dir);
        // En ligne aussi, il saute le premier segment d'une liste ou d'un modèle à `$Time$`.
        let skips = ["dash_list", "dash_template_time"].contains(&name);
        let skipped = if skips { reps.len() } else { 0 };
        assert_eq!(left.len(), skipped, "{name} : {left:?}");
        let text = std::fs::read_to_string(&copy.out.manifest).unwrap();
        let count = |tag: &str| text.matches(tag).count();
        assert_eq!(count("<Representation "), reps.len(), "{name}\n{text}");
        assert_eq!(count("<AdaptationSet "), reps.len(), "{name}\n{text}");
        assert_eq!(count("<Period "), 1, "{name}\n{text}");
    });
}

/// `name` du corpus servi en direct : `edits` appliqués à son MPD, sa Period commencée il y a 11 s, et une
/// fenêtre de 6 s.
fn live_mpd(name: &str, edits: &[(&str, &str)]) -> (TestServer, Url, TempDir) {
    let root = tempfile::tempdir().unwrap();
    let from = corpus_file(name);
    twin(from.parent().unwrap(), root.path());
    let now = std::time::SystemTime::now();
    let now = now.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let start = format!("<Period id=\"0\" start=\"PT{}S\"", now - 11);
    let mut text = std::fs::read_to_string(from).unwrap();
    let live = [
        (
            "type=\"static\"",
            "type=\"dynamic\" availabilityStartTime=\"1970-01-01T00:00:00Z\" minimumUpdatePeriod=\"PT2S\" timeShiftBufferDepth=\"PT6S\"",
        ),
        ("mediaPresentationDuration=\"PT12.0S\"", ""),
        ("<Period id=\"0\" start=\"PT0.0S\"", &start),
    ];
    for (a, b) in live.iter().chain(edits) {
        assert!(text.contains(a), "{name} : {a}");
        text = text.replace(a, b);
    }
    std::fs::write(root.path().join("manifest.mpd"), text).unwrap();
    let server = TestServer::start(root.path().to_owned());
    let url = server.url("manifest.mpd");
    (server, url, root)
}

/// La copie d'un direct est un contenu fini : `FFmpeg` la lit sans le serveur, du premier au dernier segment
/// copié, et s'arrête.
#[covers("COPY.PLAY.01")]
#[test]
fn the_copy_of_a_live_is_read_to_its_end() {
    let at = |period, set, rep| RepRef { period, set, rep };
    let endless = ("d=\"25600\" r=\"5\"", "d=\"25600\" r=\"-1\"");
    let cases = [
        ("dash_template_number", vec![at(0, 0, 0), at(0, 1, 0)], None),
        // Sans l'audio, plus long que la fenêtre : `FFmpeg` s'arrête avec le premier flux fini.
        ("dash_timeline_number", vec![at(0, 0, 1)], Some(endless)),
        ("dash_template_time", vec![at(0, 0, 0)], Some(endless)),
        // Une Period à la fois : `FFmpeg` n'en lit qu'une.
        ("dash_dynamic", vec![at(0, 0, 2), at(0, 1, 0)], None),
        ("dash_dynamic", vec![at(1, 0, 0), at(1, 1, 0)], None),
        ("hls_ts_window", vec![], None),
    ];
    each(cases.to_vec(), |(name, reps, edit)| {
        let (server, url, dir, _tmp) = if name == "dash_dynamic" || reps.is_empty() {
            let (server, url, dir) = served(name);
            (server, url, dir, None)
        } else {
            let (server, url, tmp) = live_mpd(name, edit.as_slice());
            (server, url, tmp.path().to_owned(), Some(tmp))
        };
        let p = if reps.is_empty() {
            everything(&url)
        } else {
            let choice = DashCopyChoice {
                reps: Some(reps.clone()),
                ..DashCopyChoice::default()
            };
            plan(&url, &CopyChoice::default(), &choice)
        };
        assert!(p.live, "{name}");
        let started = std::time::Instant::now();
        let (copy, left, _) = read_without_server(name, &p, server, &dir);
        assert_eq!(left, Vec::<String>::new(), "{name}");
        // Il attendrait 15 s la suite d'une playlist sans fin.
        assert!(started.elapsed() < Duration::from_secs(12), "{name}");
        let text = std::fs::read_to_string(&copy.out.manifest).unwrap();
        assert!(!text.contains("dynamic"), "{name}\n{text}");
        assert!(table(&copy.out.folder).head.live, "{name}");
    });
}

/// Dossier hostile, tel qu'écrit dans le manifeste (`&` en entité dans un MPD), et chemin que le serveur
/// voit, depuis le dossier du manifeste.
const HOSTILE: [(&str, &str); 14] = [
    ("a%23b/", "a%23b/"),
    ("a%3Fb/", "a%3Fb/"),
    ("a&amp;b/", "a&amp;b/"),
    ("a&b;/", "a&b;/"),
    ("a&b/", "a&b/"),
    ("a$$b/", "a$$b/"),
    ("$Number$/", "$Number$/"),
    ("\u{202e}té/", "%E2%80%AEt%C3%A9/"),
    ("%2e%2e%2fx/", "%2e%2e%2fx/"),
    ("..%5C..%5Cx/", "..%5C..%5Cx/"),
    ("correspondance.txt/", "correspondance.txt/"),
    (".verrou/", ".verrou/"),
    ("../../../haut/", "../../haut/"),
    ("/abs/v1/", "../../abs/v1/"),
];

/// Copie les fichiers de `from` dans `to`.
fn twin(from: &Path, to: &Path) {
    for file in walk(from) {
        let at = to.join(&file);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::copy(from.join(&file), at).unwrap();
    }
}

/// Dossier servi, dont `d/e/` est celui du manifeste : les fichiers de `from` y sont sous chaque nom
/// hostile, et sous un nom très long.
fn hostile_server(from: &Path) -> TempDir {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().join("d/e");
    std::fs::create_dir_all(&base).unwrap();
    let long = long();
    for on_disk in HOSTILE.iter().map(|h| h.1).chain([long.as_str()]) {
        let at = match on_disk.strip_prefix("../../") {
            Some(top) => root.path().join(top),
            None => base.join(on_disk),
        };
        twin(from, &at);
    }
    root
}

fn long() -> String {
    "l".repeat(250) + "/"
}

/// Lit la copie du manifeste `path` de `root` : confinée, sans réseau, aux noms fabriqués, avec les
/// images de l'entrée `name` du corpus, dont elle a le contenu. `refused` : adresses que la copie refuse.
/// Rend les chemins demandés au serveur.
fn hostile_copy(name: &str, root: &Path, path: &str, refused: usize) -> BTreeSet<String> {
    let server = TestServer::start(root.to_owned());
    let p = everything(&server.url(path));
    let copy = Copied::new(&p, root);
    let missing = &copy.out.missing;
    assert_eq!(missing.len(), refused, "{name} : {missing:?}");
    for f in walk(&copy.out.folder) {
        let ours = LocalName::parse(&f).is_some() || f == ".verrou" || f == TABLE;
        assert!(ours, "{name} : {f}");
    }
    let t = copy.read(name);
    assert_eq!(t.connected, [], "{name}");
    // Ni les fichiers du serveur, ni le témoin désigné par `file:`.
    assert!(t.outside(root, Path::new("/absent")).is_empty(), "{name}");
    let plain = read_by_ffmpeg(name, &corpus_file(name));
    assert!(plain.frames > 0);
    assert_eq!(t.frames, plain.frames, "{name}");
    server.requests().into_iter().map(|r| r.1).collect()
}

/// Début du chemin que le serveur voit pour le nom hostile de rang `k`.
fn asked_as(k: usize) -> String {
    let on_disk = HOSTILE.get(k).map_or_else(long, |h| h.1.to_owned());
    match on_disk.strip_prefix("../../") {
        Some(top) => format!("/{top}"),
        None => format!("/d/e/{on_disk}"),
    }
}

/// Noms hostiles du serveur, en HLS (variantes, segments, inits) et dans tous les adressages DASH. Une playlist
/// du même nom que le dossier de ses segments : `playlist_and_folder_of_the_same_name_are_copied`
/// (`copy_layout.rs`).
#[covers("COPY.PLAY.01", "COPY.NAME.01")]
#[test]
fn ffmpeg_and_hostile_servers() {
    // Une douzaine d'adresses par contenu HLS : à eux deux, tous les noms.
    let hls = [("hls_ts_ref", 0), ("hls_cmaf", 3)];
    let dash = [
        "dash_template_number",
        "dash_template_time",
        "dash_timeline_number",
        "dash_single_file",
        "dash_list",
    ];
    // Trois Representations par MPD : chacune son nom.
    let dash = dash
        .into_iter()
        .flat_map(|n| (0..=4).map(move |k| (n, k * 3)));
    let asked = Mutex::new(BTreeMap::<&str, BTreeSet<String>>::new());
    each(hls.into_iter().chain(dash).collect(), |(name, first)| {
        let dir = corpus_file(name).parent().unwrap().to_owned();
        let (family, paths) = if name.starts_with("hls") {
            ("HLS", hostile_playlists(name, &dir, first))
        } else {
            (name, hostile_mpd(name, &dir, first))
        };
        let mut asked = asked.lock().unwrap();
        asked.entry(family).or_default().extend(paths);
    });
    // Chaque nom hostile a bien servi, en HLS et dans chaque adressage DASH.
    let asked = asked.into_inner().unwrap();
    assert_eq!(asked.len(), 6);
    for (family, paths) in asked {
        for k in 0..=HOSTILE.len() {
            let start = asked_as(k);
            let used = paths.iter().any(|p| p.starts_with(&start));
            assert!(used, "{family} : {start} jamais demandé : {paths:?}");
        }
    }
}

/// Rang `k` de la liste des noms hostiles, le très long compris.
fn hostile(k: usize) -> String {
    let all = HOSTILE.iter().map(|h| h.0.to_owned()).chain([long()]);
    all.cycle().nth(k).unwrap()
}

/// Chaque segment, chaque init et chaque playlist sous un nom hostile, et un segment qui désigne un fichier
/// local. Noms pris à partir du rang `first` ; rend les chemins demandés au serveur.
fn hostile_playlists(name: &str, dir: &Path, first: usize) -> BTreeSet<String> {
    let root = hostile_server(dir);
    let mut k = first;
    let mut next = || {
        k += 1;
        hostile(k - 1)
    };
    let witness = root.path().join("temoin.ts");
    std::fs::write(&witness, "temoin").unwrap();
    let master = std::fs::read_to_string(dir.join("master.m3u8")).unwrap();
    let mut out = String::new();
    for line in master.lines() {
        if line.starts_with('#') || line.is_empty() {
            writeln!(out, "{line}").unwrap();
            continue;
        }
        let (folder, _) = line.rsplit_once('/').unwrap();
        // Depuis la playlist, elle-même en `d/e/liste…/`, d'où un étage de plus.
        let list = format!("liste&{folder};%23/index.m3u8");
        let text = std::fs::read_to_string(dir.join(line)).unwrap();
        let text: String = text
            .lines()
            .map(|l| match l.split_once("URI=\"") {
                Some((tag, uri)) => format!("{tag}URI=\"{}\n", moved(&next(), folder, uri)),
                None if l.starts_with('#') || l.is_empty() => format!("{l}\n"),
                None => format!("{}\n", moved(&next(), folder, l)),
            })
            .collect();
        let local = format!("#EXTINF:2,\nfile://{}\n#EXT-X-ENDLIST", witness.display());
        let text = text.replace("#EXT-X-ENDLIST", &local);
        let at = root.path().join("d/e").join(&list);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
        writeln!(out, "{list}").unwrap();
    }
    std::fs::write(root.path().join("d/e/master.m3u8"), out).unwrap();
    hostile_copy(name, root.path(), "d/e/master.m3u8", 1)
}

/// `uri`, du dossier `folder`, prise sous le nom hostile `name` depuis un dossier voisin.
fn moved(name: &str, folder: &str, uri: &str) -> String {
    let up = if name.starts_with('/') { "" } else { "../" };
    format!("{up}{name}{folder}/{uri}")
}

/// Chaque Representation de `name` sous un nom hostile, à partir du rang `first` ; rend les chemins demandés
/// au serveur.
fn hostile_mpd(name: &str, dir: &Path, first: usize) -> BTreeSet<String> {
    let root = hostile_server(dir);
    let text = std::fs::read_to_string(dir.join("manifest.mpd")).unwrap();
    let mut rep = 0;
    let mut out = String::new();
    for line in text.lines() {
        rep += usize::from(line.contains("<Representation "));
        let folder = hostile((first + rep).saturating_sub(1)).replace('&', "&amp;");
        // « $ » s'écrit « $$ » dans un modèle.
        let folder = if line.contains("$RepresentationID$") {
            folder.replace('$', "$$")
        } else {
            folder
        };
        let mut line = line.to_owned();
        for at in ["media=\"", "initialization=\"", "sourceURL=\"", "<BaseURL>"] {
            line = line.replace(at, &format!("{at}{folder}"));
        }
        writeln!(out, "{line}").unwrap();
    }
    std::fs::write(root.path().join("d/e/manifest.mpd"), out).unwrap();
    hostile_copy(name, root.path(), "d/e/manifest.mpd", 0)
}
