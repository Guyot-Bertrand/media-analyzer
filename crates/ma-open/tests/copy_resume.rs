//! Reprise d'une copie locale (M8g, `COPY.RESUME.01`) : quel dossier reprendre, ce qui est gardé,
//! remplacé ou laissé, et le balayage des partiels. Serveur de test local, dossiers temporaires.

#[path = "common/copying.rs"]
mod copying;

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use copying::{
    NO_LIMIT, OnPart, again, client, copy, copy_with, fresh, only_folder, opened, plant, table,
    walk,
};
use ma_io::NetErrorKind;
use ma_open::ott::RepRef;
use ma_open::ott::copy::dir::CopyDir;
use ma_open::ott::copy::names::{CopyDate, CopyName, Names};
use ma_open::ott::copy::resume::{Folder, Launch, candidates, folder, launch, sweep_copies};
use ma_open::ott::copy::table::{Entry, TABLE, TableChoice};
use ma_open::ott::copy::{
    BudgetCause, CopyBudget, CopyChoice, CopyError, CopyOutcome, CopyPlan, CopyTarget,
    DashCopyChoice, MissingReason, PlanLimits, plan_dash, plan_hls, plan_hls_with,
};
use ma_testkit::dash::{DashFixture, DashSpec};
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::{Fault, TestServer};
use ma_trace::covers;
use url::Url;

/// Contenu HLS servi, et la destination de ses copies.
struct Hls {
    fx: HlsFixture,
    server: TestServer,
    dest: tempfile::TempDir,
}

fn hls(variants: usize, segments: usize) -> Hls {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", variants, segments));
    let server = TestServer::start(fx.dir().to_path_buf());
    let dest = tempfile::tempdir().unwrap();
    Hls { fx, server, dest }
}

fn variants(v: &[u32]) -> CopyChoice {
    CopyChoice {
        variants: Some(v.to_vec()),
        ..CopyChoice::default()
    }
}

impl Hls {
    fn url(&self) -> Url {
        self.server.url(self.fx.master())
    }

    fn plan(&self, choice: &CopyChoice) -> CopyPlan {
        let none = AtomicBool::new(false);
        plan_hls(&client(), &self.url(), choice, Names::new(), true, &none).expect("plan")
    }

    /// Copie arrêtée dès que `files` fichiers sont faits, un à la fois.
    fn stopped(&self, p: &CopyPlan, target: &CopyTarget, files: u32) -> PathBuf {
        let stop = AtomicBool::new(false);
        let r = copy_with(p, self.dest.path(), target, 1, &NO_LIMIT, &stop, &|x| {
            stop.store(x.files_done >= files, Ordering::SeqCst);
        });
        assert!(matches!(r, Err(CopyError::Net(_))), "{r:?}");
        std::fs::canonicalize(only_folder(self.dest.path())).unwrap()
    }

    /// Copie comme l'application la lance : reprise si elle peut l'être.
    fn launch(&self, choice: &CopyChoice) -> Launch {
        started(
            &self.url(),
            &TableChoice::Hls(choice.clone()),
            self.dest.path(),
        )
    }

    fn run(&self, choice: &CopyChoice) -> CopyOutcome {
        ran(&self.launch(choice), self.dest.path())
    }

    /// Chemins demandés par `GET` depuis la requête `from`, sondages de tête exclus.
    fn gets(&self, from: usize) -> Vec<String> {
        let all = self.server.requests().split_off(from);
        let whole = all.into_iter().filter(|r| r.0 == "GET" && r.2.is_none());
        whole.map(|r| r.1).collect()
    }

    fn segment(&self, v: usize, k: usize) -> String {
        format!("/{}", self.fx.segment(v, k))
    }

    /// Donne au segment `k` de la variante 0, sur le serveur, `bytes`.
    fn serve(&self, k: usize, bytes: &[u8]) {
        std::fs::write(self.fx.dir().join(self.fx.segment(0, k)), bytes).unwrap();
    }

    fn served(&self, k: usize) -> Vec<u8> {
        std::fs::read(self.fx.dir().join(self.fx.segment(0, k))).unwrap()
    }
}

fn started(url: &Url, choice: &TableChoice, dest: &Path) -> Launch {
    try_started(url, choice, dest).expect("lancement")
}

fn try_started(url: &Url, choice: &TableChoice, dest: &Path) -> Result<Launch, CopyError> {
    let (c, none) = (client(), AtomicBool::new(false));
    let name = CopyName::new(url, &CopyDate::parse("2026-12-30").unwrap());
    let make = |choice: &TableChoice, names: Names| match choice {
        TableChoice::Hls(h) => plan_hls(&c, url, h, names, true, &none),
        TableChoice::Dash(d) => plan_dash(&c, url, d, names, &none),
    };
    launch(dest, url, choice, &name, &make, &none)
}

fn ran(l: &Launch, dest: &Path) -> CopyOutcome {
    let none = AtomicBool::new(false);
    copy_with(&l.plan, dest, &l.target, 4, &NO_LIMIT, &none, &|_| {}).expect("copie")
}

/// Contenu, inœud et date de chaque fichier de `folder`.
fn state(folder: &Path) -> BTreeMap<String, (Vec<u8>, u64, SystemTime)> {
    let of = |f: String| {
        let path = folder.join(&f);
        let m = std::fs::metadata(&path).unwrap();
        let id = (
            std::fs::read(&path).unwrap(),
            m.ino(),
            m.modified().unwrap(),
        );
        (f, id)
    };
    walk(folder).into_iter().map(of).collect()
}

fn reasons(out: &CopyOutcome) -> Vec<&MissingReason> {
    out.missing.iter().map(|m| &m.reason).collect()
}

fn witness(path: &Path) {
    assert_eq!(
        std::fs::read(path).unwrap(),
        b"temoin",
        "{}",
        path.display()
    );
}

/// Fichier étranger posé pendant une **reprise**, à une place que la table disait attendue : cette
/// reprise le voit, les suivantes ne le remplacent pas.
#[covers("COPY.SAFE.01")]
#[test]
fn a_foreign_file_met_by_a_resume_stays_foreign() {
    let h = hls(1, 4);
    let p = h.plan(&CopyChoice::default());
    let folder = h.stopped(&p, &fresh(&p.origin), 1);
    let mine = folder.join("v1/seg-00002.ts");
    let old = CopyTarget::Existing(folder.clone());
    let stop = AtomicBool::new(false);
    // Posé pendant le `GET` de ce segment : la place était libre au contrôle.
    let budget = OnPart::new(|_, at: &Path| {
        let asked = h.server.requests().iter().any(|r| r.1.ends_with("seg1.ts"));
        if !at.join("v1/seg-00002.ts").exists() && (asked || at.join("v1/seg-00001.ts").exists()) {
            plant(at, "v1/seg-00002.ts");
        }
    });
    let r = copy_with(&p, h.dest.path(), &old, 1, &budget, &stop, &|x| {
        stop.store(x.files_done >= 2, Ordering::SeqCst);
    });
    assert!(matches!(r, Err(CopyError::Net(_))), "{r:?}");
    witness(&mine);
    for _ in 0..2 {
        let out = again(&p, &folder, NO_LIMIT).expect("reprise");
        witness(&mine);
        let taken = MissingReason::Occupied { path: mine.clone() };
        assert_eq!(reasons(&out), [&taken]);
    }
}

/// Même chose pour un manifeste : `master.m3u8`, jamais écrit, posé pendant une reprise.
#[covers("COPY.SAFE.01")]
#[test]
fn a_foreign_manifest_met_by_a_resume_stays_foreign() {
    let h = hls(1, 3);
    let p = h.plan(&CopyChoice::default());
    let folder = h.stopped(&p, &fresh(&p.origin), 1);
    let mine = folder.join("master.m3u8");
    let old = CopyTarget::Existing(folder.clone());
    let none = AtomicBool::new(false);
    let budget = OnPart::new(|_, at: &Path| {
        if !at.join("master.m3u8").exists() && at.join("v1/seg-00002.ts").exists() {
            plant(at, "master.m3u8");
        }
    });
    let r = copy_with(&p, h.dest.path(), &old, 1, &budget, &none, &|_| {});
    assert!(matches!(r, Err(CopyError::Occupied { .. })), "{r:?}");
    for _ in 0..2 {
        let r = again(&p, &folder, NO_LIMIT);
        assert!(
            matches!(&r, Err(CopyError::Occupied { path, folder: false }) if *path == mine),
            "{r:?}"
        );
        witness(&mine);
    }
}

/// Fichiers posés par l'utilisateur **après** l'arrêt, ou pendant une exécution tuée (sa table n'a rien
/// pu noter) : ni un segment attendu, ni un manifeste pas encore écrit ne sont pris pour ceux de la
/// copie. Ce que la copie a bien écrit, lui, est repris.
#[covers("COPY.SAFE.01", "COPY.RESUME.01")]
#[test]
fn files_put_after_the_stop_are_not_taken_for_ours() {
    let h = hls(1, 4);
    let p = h.plan(&CopyChoice::default());
    let folder = h.stopped(&p, &fresh(&p.origin), 2);
    plant(&folder, "v1/seg-00003.ts");
    let seg = folder.join("v1/seg-00003.ts");
    let before = h.server.requests().len();
    let out = again(&p, &folder, NO_LIMIT).expect("reprise");
    let taken = MissingReason::Occupied { path: seg.clone() };
    assert_eq!(reasons(&out), [&taken]);
    witness(&seg);
    let asked = h.server.requests()[before..].to_vec();
    let got: Vec<_> = asked.iter().filter(|r| r.0 == "GET").collect();
    assert_eq!(got.len(), 1, "{got:?}");

    let h = hls(1, 3);
    let p = h.plan(&CopyChoice::default());
    let folder = h.stopped(&p, &fresh(&p.origin), 1);
    plant(&folder, "master.m3u8");
    let r = again(&p, &folder, NO_LIMIT);
    assert!(matches!(r, Err(CopyError::Occupied { .. })), "{r:?}");
    witness(&folder.join("master.m3u8"));
}

/// Copie élargie, arrêtée juste avant ou juste après le retour de sa table à « en-cours » : les
/// originaux qu'elle venait d'écrire sont à elle, la reprise suivante aboutit.
#[covers("COPY.RESUME.01")]
#[test]
fn extension_stopped_around_its_table_is_resumed() {
    // À la création de chacun des premiers partiels : originaux, table, segments.
    for nth in 1..=5 {
        let h = hls(2, 2);
        let one = h.plan(&variants(&[0]));
        let all = h.plan(&CopyChoice::default());
        let folder = copy(&one, h.dest.path()).folder;
        let old = CopyTarget::Existing(folder.clone());
        let stop = AtomicBool::new(false);
        let budget = OnPart::new(|n, _: &Path| stop.store(n >= nth, Ordering::SeqCst));
        let r = copy_with(&all, h.dest.path(), &old, 1, &budget, &stop, &|_| {});
        assert!(matches!(r, Err(CopyError::Net(_))), "{nth} : {r:?}");
        let out = again(&all, &folder, NO_LIMIT).expect("reprise");
        assert!(out.missing.is_empty(), "{nth} : {:?}", out.missing);
        assert!(table(&folder).head.done);
    }
}

/// Le bon fichier déjà copié survit à un échec passager : longueur nulle annoncée, page d'erreur servie
/// en 200, 503, coupure. Il est compté non vérifié ; seul un 404 ou un 410 le retire.
#[covers("COPY.RESUME.01")]
#[test]
fn transient_failure_keeps_the_good_file() {
    let page = b"<!DOCTYPE html>\n<html><body>Service indisponible</body></html>\n";
    let list = b"#EXTM3U\n#EXT-X-ENDLIST\n";
    let on_get = |f: Fault| Some(Fault::OnGet(Box::new(f)));
    for (what, body, fault, kept) in [
        ("longueur 0", &b""[..], None, true),
        ("page d'erreur", page, None, true),
        ("playlist", list, None, true),
        ("503", &[0x47; 188], on_get(Fault::Status(503)), true),
        ("coupure", &[0x47; 1880], on_get(Fault::CutAfter(100)), true),
        ("404", &[0x47; 188], on_get(Fault::NotFound), false),
        ("404 partout", &[0x47; 188], Some(Fault::NotFound), false),
        ("410", &[0x47; 188], on_get(Fault::Status(410)), false),
    ] {
        let h = hls(1, 2);
        let p = h.plan(&CopyChoice::default());
        let folder = copy(&p, h.dest.path()).folder;
        let good = h.served(1);
        h.serve(1, body);
        if let Some(f) = fault {
            h.server.fault(&h.fx.segment(0, 1), f);
        }
        let out = again(&p, &folder, NO_LIMIT).expect("reprise");
        let file = folder.join("v1/seg-00002.ts");
        assert_eq!(out.replaced, 0, "{what}");
        if kept {
            assert_eq!(std::fs::read(&file).unwrap(), good, "{what}");
            assert_eq!((out.missing.len(), out.unverified), (0, 1), "{what}");
            let len = good.len() as u64;
            let is = |e: &Entry| matches!(e, Entry::Copied { len: l, .. } if *l == len);
            assert!(is(&table(&folder).entries[1]), "{what}");
        } else {
            assert!(!file.exists(), "{what}");
            assert_eq!((out.missing.len(), out.unverified), (1, 0), "{what}");
        }
    }
}

/// Table remise à « en-cours » : elle garde ce que la copie a déjà, avec ses tailles.
#[covers("COPY.TABLE.01")]
#[test]
fn a_resumed_table_keeps_what_the_copy_has() {
    let h = hls(2, 2);
    let folder = copy(&h.plan(&variants(&[0])), h.dest.path()).folder;
    let all = h.plan(&CopyChoice::default());
    let old = CopyTarget::Existing(folder.clone());
    let seen = std::sync::Mutex::new(None);
    let budget = OnPart::new(|_, at: &Path| {
        let t = table(at);
        if !t.head.done {
            seen.lock().unwrap().get_or_insert(t.entries);
        }
    });
    let none = AtomicBool::new(false);
    copy_with(&all, h.dest.path(), &old, 1, &budget, &none, &|_| {}).unwrap();
    let seen = seen.into_inner().unwrap().expect("table en cours");
    let kinds: Vec<bool> = seen
        .iter()
        .map(|e| matches!(e, Entry::Copied { .. }))
        .collect();
    assert_eq!(kinds, [true, true, false, false], "{seen:?}");
    assert!(folder.join(TABLE).is_file());
}

/// Reprise d'une copie arrêtée : seuls les fichiers manquants sont demandés, dans le même dossier.
#[covers("COPY.RESUME.01")]
#[test]
fn resume_skips_complete_files() {
    let h = hls(1, 5);
    let all = CopyChoice::default();
    let first = h.launch(&all);
    assert!(matches!(first.target, CopyTarget::New(_)));
    let folder = h.stopped(&first.plan, &first.target, 3);
    let kept = state(&folder);
    let again = h.launch(&all);
    assert_eq!(again.target, CopyTarget::Existing(folder.clone()));
    let size = |k| h.served(k).len() as u64;
    assert_eq!(again.present_bytes, size(0) + size(1) + size(2));
    let from = h.server.requests().len();
    let out = ran(&again, h.dest.path());
    assert_eq!(out.folder, folder);
    let mut asked = h.gets(from);
    asked.sort();
    assert_eq!(asked, [3, 4].map(|k| h.segment(0, k)));
    let now = state(&folder);
    for f in kept
        .keys()
        .filter(|f| f.starts_with("v1/") || f.starts_with("origine/"))
    {
        assert_eq!(kept[f], now[f], "{f}");
    }
    // Finie, puis relancée : plus rien à demander, aucun manifeste réécrit.
    let from = h.server.requests().len();
    let l = h.launch(&all);
    let read = h.gets(from).len();
    ran(&l, h.dest.path());
    assert_eq!(h.gets(from).len(), read);
    let mut last = state(&folder);
    let mut now = now;
    for f in [TABLE, ".verrou"] {
        last.remove(f);
        now.remove(f);
    }
    assert_eq!(last, now);
    // Dossier renommé : c'est toujours elle.
    let moved = folder.with_file_name("Mon film");
    std::fs::rename(&folder, &moved).unwrap();
    assert_eq!(h.launch(&all).target, CopyTarget::Existing(moved));
}

/// Choix élargi : la même copie s'étend. Noms, inœuds et dates des segments déjà là ne changent pas,
/// même si le nouveau choix, seul, les aurait rangés ailleurs.
#[covers("COPY.RESUME.01")]
#[test]
fn wider_choice_extends_without_renaming() {
    let spec = HlsSpec {
        audio_rendition: Some("fr".to_owned()),
        ..HlsSpec::new("ts_ref", 2, 2)
    };
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    let dest = tempfile::tempdir().unwrap();
    let h = Hls { fx, server, dest };
    // Le rendu audio cite les segments de la variante 0 : sans elle, ils vont dans `a1`.
    let second = CopyChoice {
        audio: true,
        ..variants(&[1])
    };
    let one = h.run(&second);
    let before = state(&one.folder);
    assert!(
        before.contains_key("a1/seg-00001.ts"),
        "{:?}",
        before.keys()
    );
    let from = h.server.requests().len();
    let l = h.launch(&variants(&[0]));
    assert_eq!(l.target, CopyTarget::Existing(one.folder.clone()));
    let out = ran(&l, h.dest.path());
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    assert_eq!((out.folder.clone(), out.foreign.len()), (one.folder, 0));
    let segments = h.gets(from).into_iter().filter(|u| u.contains("/seg"));
    assert_eq!(segments.count(), 0, "tous déjà là");
    let after = state(&out.folder);
    let rewritten = ["master.m3u8", TABLE, ".verrou"];
    for (f, was) in before
        .iter()
        .filter(|(f, _)| !rewritten.contains(&f.as_str()))
    {
        assert_eq!(after.get(f), Some(was), "{f}");
    }
    let new: Vec<_> = after.keys().filter(|f| !before.contains_key(*f)).collect();
    assert_eq!(new, ["origine/v1-index.m3u8", "v1/index.m3u8"]);
    let text = std::fs::read_to_string(out.folder.join("v1/index.m3u8")).unwrap();
    assert!(text.contains("\n../a1/seg-00001.ts\n"), "{text}");
    let choice = table(&out.folder).head.choice;
    let want = CopyChoice {
        audio: true,
        ..variants(&[0, 1])
    };
    assert_eq!(choice, TableChoice::Hls(want));
    opened(&out.manifest).expect("copie ouverte");
}

/// Choix plus étroit : rien n'est retiré, la table garde l'union.
#[covers("COPY.RESUME.01")]
#[test]
fn narrower_choice_removes_nothing() {
    let h = hls(2, 2);
    let all = h.run(&CopyChoice::default());
    let before = state(&all.folder);
    let out = h.run(&variants(&[1]));
    assert_eq!(out.folder, all.folder);
    let after = state(&all.folder);
    assert!(before.keys().eq(after.keys()));
    assert_eq!(before["master.m3u8"], after["master.m3u8"]);
    let choice = table(&all.folder).head.choice;
    assert_eq!(choice, TableChoice::Hls(CopyChoice::default()));
}

/// Manifestes changés, dont ceux d'un direct : nouvelle copie, la première intacte, tous les segments
/// redemandés.
#[covers("COPY.RESUME.01")]
#[test]
fn changed_manifest_makes_a_second_copy() {
    for live in [false, true] {
        let h = hls(1, 3);
        let path = h.fx.dir().join(h.fx.media(0));
        let text = std::fs::read_to_string(&path).unwrap();
        let text = if live {
            text.replace("#EXT-X-ENDLIST\n", "")
        } else {
            text
        };
        std::fs::write(&path, &text).unwrap();
        let one = h.run(&CopyChoice::default());
        assert_eq!(one.live, live);
        let before = state(&one.folder);
        std::fs::write(&path, text.replacen("#EXTINF", "# changé\n#EXTINF", 1)).unwrap();
        let from = h.server.requests().len();
        let two = h.run(&CopyChoice::default());
        let name = one.folder.file_name().unwrap().to_str().unwrap();
        assert_eq!(two.folder, one.folder.with_file_name(format!("{name}-2")));
        assert_eq!(state(&one.folder), before);
        let asked = h.gets(from);
        for k in 0..3 {
            assert!(asked.contains(&h.segment(0, k)), "{asked:?}");
        }
        // La plus récente aux mêmes manifestes est reprise.
        assert_eq!(h.run(&CopyChoice::default()).folder, two.folder);
    }
}

/// Même texte, autre adresse finale : les URI relatives mènent ailleurs, ce n'est pas la même copie. Un
/// jeton qui change dans la requête n'y fait rien.
#[covers("COPY.RESUME.01")]
#[test]
fn same_text_from_elsewhere_is_another_copy() {
    let h = hls(1, 1);
    let at = |p: &str| {
        let all = std::fs::read(h.fx.dir().join(h.fx.media(0))).unwrap();
        std::fs::create_dir_all(h.fx.dir().join(p).parent().unwrap()).unwrap();
        std::fs::write(h.fx.dir().join(p), all).unwrap();
    };
    at("un/x.m3u8");
    at("deux/x.m3u8");
    let asked = format!("/{}", h.fx.media(0));
    let mut folders = Vec::new();
    for to in ["un/x.m3u8?j=1", "un/x.m3u8?j=2", "deux/x.m3u8?j=2"] {
        h.server.clear_faults(&asked);
        h.server
            .fault(&asked, Fault::Redirect(h.server.url(to).to_string()));
        folders.push(h.run(&CopyChoice::default()).folder);
    }
    assert_eq!(folders[0], folders[1]);
    assert_ne!(folders[1], folders[2]);
}

/// MPD en direct : jamais repris, même au texte identique ; ses segments dépendent de l'heure.
#[covers("COPY.RESUME.01")]
#[test]
fn dynamic_mpd_is_never_resumed() {
    let choice = TableChoice::Dash(DashCopyChoice::default());
    for (source, live) in [("dash_dynamic", true), ("dash_template_number", false)] {
        let fx = DashFixture::build(&DashSpec::new(source));
        let server = TestServer::start(fx.dir.path().to_path_buf());
        let dest = tempfile::tempdir().unwrap();
        let url = server.url("/manifest.mpd");
        let one = started(&url, &choice, dest.path());
        assert_eq!(one.plan.live, live, "{source}");
        let one = ran(&one, dest.path());
        let two = started(&url, &choice, dest.path());
        assert_eq!(matches!(two.target, CopyTarget::New(_)), live, "{source}");
        assert_eq!(
            ran(&two, dest.path()).folder != one.folder,
            live,
            "{source}"
        );
    }
}

/// « Les vidéos » est écrit en liste : une Representation demandée par son rang n'est pas perdue quand
/// une autre copie s'y ajoute, et rien n'est renommé.
#[covers("COPY.RESUME.01")]
#[test]
fn dash_choices_add_up() {
    let fx = DashFixture::build(&DashSpec::new("dash_template_number"));
    // La deuxième n'est pas une vidéo : seul son rang la demande.
    let text = std::fs::read_to_string(&fx.mpd).unwrap();
    let at = text.rfind("<Representation").unwrap();
    let odd = format!(
        "{}<Representation mimeType=\"x/y\"{}",
        &text[..at],
        &text[at + 15..]
    );
    let odd = odd.replacen("contentType=\"video\"", "", 1);
    std::fs::write(&fx.mpd, odd).unwrap();
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let dest = tempfile::tempdir().unwrap();
    let url = server.url("/manifest.mpd");
    let ask = |reps: Option<Vec<RepRef>>| {
        let choice = DashCopyChoice {
            reps,
            ..DashCopyChoice::default()
        };
        started(&url, &TableChoice::Dash(choice), dest.path())
    };
    let videos = ask(None);
    let every: Vec<RepRef> = videos.plan.reps.iter().map(|r| r.rep).collect();
    let TableChoice::Dash(DashCopyChoice { reps: Some(v), .. }) = &videos.plan.choice else {
        panic!("{:?}", videos.plan.choice);
    };
    assert!(v.len() < every.len(), "{:?}", videos.plan.reps);
    let other: Vec<RepRef> = every.iter().filter(|r| !v.contains(r)).copied().collect();
    let one = ran(&ask(Some(other)), dest.path());
    let before = state(&one.folder);
    let out = ran(&ask(None), dest.path());
    assert_eq!(out.folder, one.folder);
    let TableChoice::Dash(got) = table(&out.folder).head.choice else {
        panic!("copie DASH");
    };
    assert_eq!(got.reps, Some(every));
    let after = state(&out.folder);
    for f in before
        .keys()
        .filter(|f| f.contains("seg-") || f.contains("init"))
    {
        assert_eq!(after.get(f), Some(&before[f]), "{f}");
    }
    assert!(after.len() > before.len());
}

/// Fichiers qui ne sont pas de la copie : cités, jamais touchés ; au-delà de cent, comptés.
#[covers("COPY.SAFE.01", "COPY.RESUME.01")]
#[test]
fn unlisted_file_is_reported_and_kept() {
    let h = hls(1, 2);
    let folder = h.run(&CopyChoice::default()).folder;
    for f in ["notes.txt", "v1/seg-00009.ts", "origine/x.m3u8"] {
        plant(&folder, f);
    }
    let out = h.run(&CopyChoice::default());
    assert_eq!(
        out.foreign,
        ["notes.txt", "origine/x.m3u8", "v1/seg-00009.ts"]
    );
    assert_eq!(out.foreign_more, 0);
    for k in 0..200 {
        plant(&folder, &format!("photos-{k}"));
    }
    let out = h.run(&CopyChoice::default());
    assert_eq!((out.foreign.len(), out.foreign_more), (100, 103));
    witness(&folder.join("v1/seg-00009.ts"));
}

/// Dates des fichiers de `folder` perdues, comme par `cp -r` : le journal ne prouve plus rien.
fn undated(folder: &Path) {
    for f in walk(folder) {
        let f = std::fs::File::options()
            .write(true)
            .open(folder.join(f))
            .unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH).unwrap();
    }
}

/// Contenu de chaque fichier de `folder` hors de la table et du verrou.
fn contents(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    let all = state(folder).into_iter();
    let all = all.filter(|(f, _)| f != TABLE && f != ".verrou");
    all.map(|(f, (bytes, ..))| (f, bytes)).collect()
}

/// Segment tronqué, vidé, allongé ou remplacé par un autre fichier depuis la copie : reçu de nouveau et
/// remplacé, même dans une copie recopiée sans ses dates ; les autres ne sont pas redemandés.
#[covers("COPY.RESUME.01", "NET.DL.02")]
#[test]
fn a_damaged_segment_is_received_again() {
    for dated in [true, false] {
        let h = hls(1, 5);
        let folder = h.run(&CopyChoice::default()).folder;
        let whole = contents(&folder);
        let seg = |k: usize| folder.join(format!("v1/seg-0000{k}.ts"));
        std::fs::write(seg(1), &whole["v1/seg-00001.ts"][..1000]).unwrap();
        std::fs::write(seg(2), b"").unwrap();
        let more = [&whole["v1/seg-00003.ts"][..], b"x"].concat();
        std::fs::write(seg(3), more).unwrap();
        plant(&folder, "v1/seg-00004.ts");
        if !dated {
            undated(&folder);
        }
        let from = h.server.requests().len();
        let out = h.run(&CopyChoice::default());
        assert_eq!(out.folder, folder);
        assert_eq!(reasons(&out), [&MissingReason::Refused; 0], "{dated}");
        let counts = (out.repaired, out.replaced, out.unverified);
        assert_eq!(counts, (4, 0, 0), "{dated}");
        assert_eq!(contents(&folder), whole, "{dated}");
        let mut asked = h.gets(from);
        asked.retain(|p| p.contains("/seg"));
        asked.sort();
        let want: Vec<String> = (0..4).map(|k| h.segment(0, k)).collect();
        assert_eq!(asked, want, "{dated}");
        // Réparée : plus rien à dire.
        assert_eq!(h.run(&CopyChoice::default()).repaired, 0);
    }
}

/// Réparation impossible (serveur, réponse qui n'est pas un média, place, annulation) : le fichier présent
/// est gardé avec sa raison, la copie le dit abîmé à l'ouverture, et la relance suivante le répare.
#[covers("COPY.RESUME.01", "COPY.SAFE.01", "COPY.OPEN.01")]
#[test]
fn a_failed_repair_keeps_the_file() {
    let unreachable = |s| MissingReason::Unreachable(NetErrorKind::Status(s));
    for (fault, budget, why) in [
        (Some(Fault::Status(503)), NO_LIMIT, Some(unreachable(503))),
        (Some(Fault::NotFound), NO_LIMIT, Some(unreachable(404))),
        (
            Some(Fault::Redirect("/master.m3u8".to_owned())),
            NO_LIMIT,
            Some(MissingReason::NotMedia),
        ),
        (None, 20_000, None),
        (None, NO_LIMIT, None),
    ] {
        let h = hls(1, 3);
        let one = h.run(&CopyChoice::default());
        let folder = one.folder;
        let whole = contents(&folder);
        plant(&folder, "v1/seg-00002.ts");
        if let Some(fault) = fault {
            h.server.fault(&h.fx.segment(0, 1), fault);
        }
        let p = h.plan(&CopyChoice::default());
        let old = CopyTarget::Existing(folder.clone());
        let stop = AtomicBool::new(false);
        let halted = budget == NO_LIMIT && why.is_none();
        let out = copy_with(&p, h.dest.path(), &old, 1, &budget, &stop, &|x| {
            stop.store(halted && x.files_done == 1, Ordering::SeqCst);
        });
        match (&why, &out) {
            (Some(why), Ok(out)) => {
                assert_eq!(reasons(out), [why]);
                assert!(out.missing[0].kept);
                assert_eq!((out.repaired, out.replaced), (0, 0));
            }
            (None, Err(CopyError::NoSpace { .. })) if !halted => {}
            (None, Err(CopyError::Net(e))) if halted && e.kind == NetErrorKind::Cancelled => {}
            _ => panic!("{why:?} {out:?}"),
        }
        witness(&folder.join("v1/seg-00002.ts"));
        assert_eq!(table(&folder).head.done, why.is_some(), "{why:?}");
        let (_, r) = opened(&one.manifest).expect("copie ouverte");
        let read = r.open(&ma_open::Location::Url(h.server.url(&h.fx.segment(0, 1))));
        let altered = matches!(
            &read,
            Err(ma_io::IoError::Net {
                kind: NetErrorKind::CopyAltered,
                ..
            })
        );
        assert!(altered, "{why:?} {:?}", read.err());
        h.server.clear_faults(&h.fx.segment(0, 1));
        let out = h.run(&CopyChoice::default());
        assert_eq!((out.folder, out.repaired), (folder.clone(), 1), "{why:?}");
        assert_eq!(contents(&folder), whole, "{why:?}");
    }
}

/// Page d'erreur servie avec un statut 200 : elle ne remplace pas un segment abîmé, même vide ou devenu
/// du texte, et n'est pas comptée comme une réparation.
#[covers("COPY.RESUME.01")]
#[test]
fn an_error_page_repairs_nothing() {
    let html = "<!DOCTYPE html><html><body>Accès refusé</body></html>";
    let latin: Vec<u8> = html.chars().map(|c| u8::try_from(c).unwrap()).collect();
    let wide: Vec<u8> = html.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let zipped = [&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3][..], &[0xb3; 40]].concat();
    for page in [html.as_bytes(), b"{}", b"", &latin, &wide, &zipped] {
        let h = hls(1, 4);
        let folder = h.run(&CopyChoice::default()).folder;
        let whole = contents(&folder);
        let good = [h.served(0), h.served(1), h.served(2)];
        let seg = |k: usize| folder.join(format!("v1/seg-0000{k}.ts"));
        std::fs::write(seg(1), b"").unwrap();
        std::fs::write(seg(2), b"temoin").unwrap();
        // Tronqué, sa tête est encore celle d'un TS.
        std::fs::write(seg(3), &good[2][..1000]).unwrap();
        for k in 0..3 {
            h.serve(k, page);
        }
        let out = h.run(&CopyChoice::default());
        assert_eq!(reasons(&out), [&MissingReason::NotMedia; 3], "{page:?}");
        assert_eq!((out.repaired, out.replaced), (0, 0), "{page:?}");
        assert_eq!(std::fs::read(seg(1)).unwrap(), b"");
        witness(&seg(2));
        assert_eq!(std::fs::read(seg(3)).unwrap(), good[2][..1000]);
        for (k, bytes) in good.iter().enumerate() {
            h.serve(k, bytes);
        }
        assert_eq!(h.run(&CopyChoice::default()).repaired, 3, "{page:?}");
        assert_eq!(contents(&folder), whole);
    }
}

/// La même page, servie avec une autre taille à la place d'un segment **intact** dont rien ne dit le type
/// (chiffré) : il est gardé, et rien n'est compté remplacé.
#[covers("COPY.RESUME.01")]
#[test]
fn an_error_page_does_not_replace_an_intact_segment() {
    let html = "<!DOCTYPE html><html><body>Accès refusé</body></html>";
    let latin: Vec<u8> = html.chars().map(|c| u8::try_from(c).unwrap()).collect();
    let wide: Vec<u8> = html.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let zipped = [&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3][..], &[0xb3; 40]].concat();
    for page in [html.as_bytes(), &latin, &wide, &zipped] {
        let h = hls(1, 2);
        let opaque: Vec<u8> = (0..=255u8)
            .cycle()
            .take(4000)
            .map(|i| i.wrapping_mul(167).wrapping_add(129))
            .collect();
        for k in 0..2 {
            h.serve(k, &opaque);
        }
        let folder = h.run(&CopyChoice::default()).folder;
        let whole = contents(&folder);
        assert_eq!(whole["v1/seg-00001.ts"], opaque);
        for k in 0..2 {
            h.serve(k, page);
        }
        let out = h.run(&CopyChoice::default());
        assert_eq!((out.repaired, out.replaced), (0, 0), "{page:?}");
        assert_eq!(out.unverified, 2, "{page:?}");
        assert_eq!(reasons(&out), [&MissingReason::Refused; 0], "{page:?}");
        assert_eq!(contents(&folder), whole, "{page:?}");
    }
}

/// Réponse sans longueur, coupée par la fermeture de la connexion : la taille que donne `HEAD`, à défaut
/// celle que la table note, dit qu'elle est incomplète. Elle ne répare rien, ne remplace rien et ne passe pas
/// pour un segment copié. Entière, ou sans rien à quoi la comparer, elle est admise.
#[covers("COPY.RESUME.01", "NET.DL.02")]
#[test]
fn a_body_cut_without_a_length_is_not_complete() {
    let no_length = || Fault::OnGet(Box::new(Fault::NoLength));
    let cut = MissingReason::Unreachable(NetErrorKind::Protocol);
    for head in [true, false] {
        let h = hls(1, 2);
        let folder = h.run(&CopyChoice::default()).folder;
        let whole = contents(&folder);
        let seg = folder.join("v1/seg-00002.ts");
        let good = h.served(1);
        // Abîmé, puis reçu coupé.
        std::fs::write(&seg, b"").unwrap();
        let path = h.fx.segment(0, 1);
        h.server.fault(&path, no_length());
        h.server
            .fault(&path, Fault::OnGet(Box::new(Fault::CutAfter(1880))));
        if !head {
            h.server.fault(&path, Fault::NoHead);
        }
        let out = h.run(&CopyChoice::default());
        assert_eq!(reasons(&out), [&cut], "HEAD : {head}");
        assert_eq!((out.repaired, out.replaced), (0, 0), "HEAD : {head}");
        assert_eq!(std::fs::read(&seg).unwrap(), b"", "HEAD : {head}");
        // Entier.
        h.server.clear_faults(&path);
        h.server.fault(&path, no_length());
        if !head {
            h.server.fault(&path, Fault::NoHead);
        }
        assert_eq!(h.run(&CopyChoice::default()).repaired, 1, "HEAD : {head}");
        assert_eq!(contents(&folder), whole, "HEAD : {head}");

        // Intact, d'une autre taille sur le serveur : gardé.
        if head {
            h.serve(1, &[&good[..], &good[..]].concat());
            h.server
                .fault(&path, Fault::OnGet(Box::new(Fault::CutAfter(1880))));
            let out = h.run(&CopyChoice::default());
            assert_eq!((out.missing.len(), out.replaced, out.unverified), (0, 0, 1));
            assert_eq!(contents(&folder), whole);
        }
    }
    // Copie neuve.
    for (head, missing) in [(true, 1), (false, 0)] {
        let h = hls(1, 2);
        let path = h.fx.segment(0, 1);
        h.server.fault(&path, no_length());
        h.server
            .fault(&path, Fault::OnGet(Box::new(Fault::CutAfter(1880))));
        if !head {
            h.server.fault(&path, Fault::NoHead);
        }
        let out = h.run(&CopyChoice::default());
        assert_eq!(out.missing.len(), missing, "HEAD : {head}");
        assert!(reasons(&out).iter().all(|r| **r == cut), "HEAD : {head}");
    }
}

/// Segment que le système refuse de lire un moment : dit, mais sa ligne « copié » reste, et la relance
/// suivante le retrouve ou le répare.
#[covers("COPY.RESUME.01", "COPY.TABLE.01")]
#[test]
fn a_file_unreadable_for_a_while_stays_copied() {
    use std::os::unix::fs::PermissionsExt;
    let h = hls(1, 2);
    let folder = h.run(&CopyChoice::default()).folder;
    let whole = contents(&folder);
    let before = table(&folder).entries;
    let seg = folder.join("v1/seg-00001.ts");
    let allow = |mode| {
        std::fs::set_permissions(&seg, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o000);
    if std::fs::File::open(&seg).is_ok() {
        return; // Superutilisateur : aucun droit ne l'arrête.
    }
    let out = h.run(&CopyChoice::default());
    assert_eq!(reasons(&out), [&MissingReason::Unwritable]);
    assert_eq!(table(&folder).entries, before);
    allow(0o644);
    std::fs::write(&seg, b"").unwrap();
    undated(&folder);
    assert_eq!(h.run(&CopyChoice::default()).repaired, 1);
    assert_eq!(contents(&folder), whole);
}

/// Un lien ou un dossier à la place d'un segment copié n'est ni suivi ni remplacé.
#[covers("COPY.SAFE.01")]
#[test]
fn only_a_file_is_repaired() {
    let h = hls(1, 3);
    let folder = h.run(&CopyChoice::default()).folder;
    let away = h.dest.path().join("ailleurs");
    std::fs::write(&away, b"temoin").unwrap();
    let [link, dir] = [1, 2].map(|k| folder.join(format!("v1/seg-0000{k}.ts")));
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&away, &link).unwrap();
    std::fs::remove_file(&dir).unwrap();
    std::fs::create_dir(&dir).unwrap();
    plant(&dir, "mien");
    for _ in 0..2 {
        let out = h.run(&CopyChoice::default());
        let got = reasons(&out);
        assert!(
            matches!(
                got[..],
                [MissingReason::Link { .. }, MissingReason::Occupied { .. }]
            ),
            "{got:?}"
        );
        assert_eq!(out.repaired, 0);
        witness(&away);
        assert!(link.is_symlink());
        witness(&dir.join("mien"));
    }
}

/// Manifeste réécrit ou reçu, abîmé dans une copie finie : remis, dates perdues ou non. D'une copie
/// arrêtée, un manifeste réécrit non prouvé reste celui d'un autre programme.
#[covers("COPY.RESUME.01")]
#[test]
fn a_damaged_manifest_is_written_again() {
    for dated in [true, false] {
        let h = hls(1, 2);
        let folder = h.run(&CopyChoice::default()).folder;
        let whole = contents(&folder);
        for f in ["master.m3u8", "v1/index.m3u8", "origine/v1-index.m3u8"] {
            plant(&folder, f);
        }
        if !dated {
            undated(&folder);
        }
        let out = h.run(&CopyChoice::default());
        assert_eq!((out.folder, out.repaired), (folder.clone(), 3), "{dated}");
        assert_eq!(contents(&folder), whole, "{dated}");
        assert_eq!(h.run(&CopyChoice::default()).repaired, 0);
    }
}

/// Copie recopiée sans ses dates, puis élargie : ses manifestes sont réécrits, sans être dits abîmés.
#[covers("COPY.RESUME.01")]
#[test]
fn an_undated_copy_is_extended() {
    let h = hls(2, 2);
    let folder = h.run(&variants(&[0])).folder;
    undated(&folder);
    let out = h.run(&CopyChoice::default());
    assert_eq!((out.folder, out.repaired), (folder, 0));
    assert_eq!(out.missing.len(), 0);
}

/// Copie élargie, interrompue : l'ancienne s'ouvre toujours, et se dit incomplète.
#[covers("COPY.RESUME.01", "COPY.OPEN.01")]
#[test]
fn interrupted_extension_still_opens() {
    let h = hls(2, 3);
    let one = h.run(&variants(&[0]));
    let l = h.launch(&CopyChoice::default());
    let folder = h.stopped(&l.plan, &l.target, 4);
    assert_eq!(folder, one.folder);
    assert!(!table(&folder).head.done);
    let (m, r) = opened(&one.manifest).expect("copie ouverte");
    assert_ne!(m.variants.len(), 0);
    let read =
        |v: usize, k: usize| r.open(&ma_open::Location::Url(h.server.url(&h.fx.segment(v, k))));
    let from = h.server.requests().len();
    for k in 0..3 {
        assert!(read(0, k).is_ok(), "{k}");
    }
    assert!(read(1, 0).is_ok(), "reçu avant l'arrêt");
    assert!(read(1, 2).is_err(), "pas reçu");
    assert_eq!(h.server.requests().len(), from);
}

/// Même contenu demandé avec d'autres identifiants, ou une autre requête : une autre adresse.
#[covers("COPY.RESUME.01")]
#[test]
fn other_credentials_are_another_address() {
    let h = hls(1, 1);
    let choice = TableChoice::Hls(CopyChoice::default());
    let mut folders = Vec::new();
    for (user, query) in [
        ("demo", None),
        ("autre", None),
        ("demo", Some("x=1")),
        ("demo", None),
    ] {
        let mut url = h.url();
        url.set_username(user).unwrap();
        url.set_password(Some("motdepasse")).unwrap();
        url.set_query(query);
        folders.push(ran(&started(&url, &choice, h.dest.path()), h.dest.path()).folder);
    }
    assert_eq!(folders[0], folders[3]);
    folders.sort();
    folders.dedup();
    assert_eq!(folders.len(), 3);
}

/// Un lien vers une copie, un dossier ordinaire, une table abîmée ou trop profonde ne sont pas des
/// copies à reprendre.
#[covers("COPY.RESUME.01")]
#[test]
fn only_real_copies_are_candidates() {
    let h = hls(1, 1);
    let folder = h.run(&CopyChoice::default()).folder;
    let away = tempfile::tempdir().unwrap();
    let real = away.path().join("copie");
    std::fs::rename(&folder, &real).unwrap();
    std::os::unix::fs::symlink(&real, h.dest.path().join("lien")).unwrap();
    std::fs::create_dir_all(h.dest.path().join("films/copie")).unwrap();
    let deep = h.dest.path().join("films/copie").join(TABLE);
    std::fs::copy(real.join(TABLE), deep).unwrap();
    let none = AtomicBool::new(false);
    assert_eq!(candidates(h.dest.path(), &h.url(), &none).len(), 0);
    // En-tête juste, corps abîmé : trouvée, mais pas reprise.
    let torn = h.dest.path().join("abimee");
    std::fs::create_dir(&torn).unwrap();
    let mut text = std::fs::read(real.join(TABLE)).unwrap();
    text.extend(b"abime\n");
    std::fs::write(torn.join(TABLE), text).unwrap();
    assert_eq!(candidates(h.dest.path(), &h.url(), &none).len(), 1);
    assert!(matches!(
        h.launch(&CopyChoice::default()).target,
        CopyTarget::New(_)
    ));
}

/// Une copie qui s'écrit ailleurs : la relance le dit, sans en faire une seconde.
#[covers("COPY.RESUME.01")]
#[test]
fn a_copy_being_written_is_busy_not_doubled() {
    let h = hls(1, 2);
    let folder = h.run(&CopyChoice::default()).folder;
    let held = CopyDir::open(&folder).unwrap();
    let _lock = held.lock().unwrap();
    let l = h.launch(&CopyChoice::default());
    let none = AtomicBool::new(false);
    let r = copy_with(
        &l.plan,
        h.dest.path(),
        &l.target,
        1,
        &NO_LIMIT,
        &none,
        &|_| {},
    );
    assert!(
        matches!(&r, Err(CopyError::Busy { path }) if *path == folder),
        "{r:?}"
    );
    assert_eq!(std::fs::read_dir(h.dest.path()).unwrap().count(), 1);
}

/// Partiels d'une instance disparue : retirés à la racine des seules copies à table valide, non
/// verrouillées ; ni plus bas, ni derrière un lien.
#[covers("COPY.RESUME.01", "NET.DL.01")]
#[test]
fn only_free_copies_are_swept() {
    let h = hls(1, 1);
    let copy = h.run(&CopyChoice::default()).folder;
    let part = ".media-analyzer-copy-999999999-1a2b-0-0.part";
    let dir = |n: &str| {
        let d = h.dest.path().join(n);
        std::fs::create_dir(&d).unwrap();
        d
    };
    let twin = |n: &str| {
        let d = dir(n);
        std::fs::copy(copy.join(TABLE), d.join(TABLE)).unwrap();
        d
    };
    let (held, bad, plain, lockless) = (twin("tenue"), twin("abimee"), dir("films"), twin("libre"));
    std::fs::write(bad.join(TABLE), "media-analyzer correspondance 1\n").unwrap();
    std::fs::create_dir(copy.join("v2")).unwrap();
    let away = tempfile::tempdir().unwrap();
    std::fs::copy(copy.join(TABLE), away.path().join(TABLE)).unwrap();
    std::os::unix::fs::symlink(away.path(), h.dest.path().join("lien")).unwrap();
    let kept = [
        held.clone(),
        bad,
        plain,
        copy.join("v2"),
        away.path().to_owned(),
    ];
    for d in kept.iter().chain([&copy, &lockless]) {
        std::fs::write(d.join(part), b"x").unwrap();
    }
    let user = copy.join("film.ts.part");
    std::fs::write(&user, b"temoin").unwrap();
    let tenue = CopyDir::open(&held).unwrap();
    let lock = tenue.lock().unwrap();
    sweep_copies(h.dest.path());
    assert!(!copy.join(part).exists() && !lockless.join(part).exists());
    assert!(!lockless.join(".verrou").exists(), "rien n'y est créé");
    for d in &kept {
        assert!(d.join(part).exists(), "{d:?}");
    }
    witness(&user);
    drop(lock);
    sweep_copies(h.dest.path());
    assert!(!held.join(part).exists());
}

/// Fichier de verrou d'un autre programme, non vide : la copie s'arrête et le nomme, sans y toucher.
#[covers("COPY.SAFE.01")]
#[test]
fn a_foreign_lock_file_is_not_written() {
    let h = hls(1, 1);
    let folder = h.run(&CopyChoice::default()).folder;
    let before = state(&folder);
    plant(&folder, ".verrou");
    let p = h.plan(&CopyChoice::default());
    let r = again(&p, &folder, NO_LIMIT);
    let lock = folder.join(".verrou");
    assert!(
        matches!(&r, Err(CopyError::Occupied { path, folder: false }) if *path == lock),
        "{r:?}"
    );
    witness(&lock);
    let mut after = state(&folder);
    after.insert(".verrou".to_owned(), before[".verrou"].clone());
    assert_eq!(after, before);
}

/// Dossier recopié sans ses dates : le journal ne prouve plus rien. Les segments de la bonne taille
/// sont gardés ; celui que le serveur a changé est remplacé ; celui qu'il n'a plus est gardé, et dit.
#[covers("COPY.RESUME.01", "COPY.SAFE.01")]
#[test]
fn a_copy_without_its_dates_is_still_resumed() {
    let h = hls(1, 3);
    let folder = h.run(&CopyChoice::default()).folder;
    undated(&folder);
    let good = std::fs::read(folder.join("v1/seg-00002.ts")).unwrap();
    h.serve(1, &good[188..]);
    h.server.fault(&h.fx.segment(0, 2), Fault::NotFound);
    let out = h.run(&CopyChoice::default());
    assert_eq!(out.folder, folder);
    let now = std::fs::read(folder.join("v1/seg-00002.ts")).unwrap();
    assert_eq!(now, good[188..]);
    assert_eq!(out.missing.len(), 0);
    assert_eq!((out.replaced, out.unverified, out.repaired), (1, 1, 0));
    assert!(folder.join("v1/seg-00003.ts").exists());
}

/// Copie, adresse et cause d'une playlist perdue ; vrai : une autre page la remplace.
fn lost<T: std::fmt::Debug>(r: Result<T, CopyError>) -> (PathBuf, String, NetErrorKind, bool) {
    match r {
        Err(CopyError::LostPlaylist { copy, net, page }) => (copy, net.url, net.kind, page),
        r => panic!("{r:?}"),
    }
}

/// Playlist d'une copie finie que le serveur ne rend plus (503, 404, page d'erreur) : la relance le dit,
/// avec la copie, l'adresse et la cause, que le choix la redemande ou que seule la copie la garde. La
/// copie reste intacte, et n'est pas doublée.
#[covers("COPY.RESUME.01")]
#[test]
fn a_lost_playlist_leaves_the_copy_untouched() {
    for (fault, kind, page) in [
        (Fault::Status(503), NetErrorKind::Status(503), false),
        (Fault::NotFound, NetErrorKind::Status(404), false),
        (
            Fault::Redirect("/seg.txt".to_owned()),
            NetErrorKind::Protocol,
            true,
        ),
    ] {
        let h = hls(2, 2);
        std::fs::write(h.fx.dir().join("seg.txt"), b"<html>panne</html>").unwrap();
        let folder = h.run(&variants(&[0])).folder;
        let before = state(&folder);
        let playlist = h.server.url(&h.fx.media(0));
        h.server.fault(&h.fx.media(0), fault);
        for choice in [variants(&[0]), CopyChoice::default(), variants(&[1])] {
            let choice = TableChoice::Hls(choice);
            let r = try_started(&h.url(), &choice, h.dest.path());
            let want = (folder.clone(), playlist.to_string(), kind.clone(), page);
            assert_eq!(lost(r), want, "{choice:?}");
        }
        // Reprise demandée quand même : refusée avant d'écrire, pour la même raison.
        let r = again(&h.plan(&CopyChoice::default()), &folder, NO_LIMIT);
        assert_eq!(lost(r), (folder.clone(), playlist.to_string(), kind, page));
        assert_eq!(state(&folder), before);
        assert_eq!(std::fs::read_dir(h.dest.path()).unwrap().count(), 1);
    }
}

/// Budget qui redemande sa permission à chaque écriture, et appelle `.1` avec le dossier `.0` alors.
struct OnAllow<F>(PathBuf, F);

impl<F: Fn(&Path) + Sync> CopyBudget for OnAllow<F> {
    fn allow(&self, written: u64, _: u64) -> u64 {
        (self.1)(&self.0);
        written
    }

    fn ceiling(&self) -> u64 {
        u64::MAX
    }
}

/// Lignes du journal de `folder` pour `name`.
fn noted(folder: &Path, name: &str) -> usize {
    let text = std::fs::read(folder.join(".verrou")).unwrap_or_default();
    let text = String::from_utf8_lossy(&text).into_owned();
    let start = format!("{name}\t");
    text.lines().filter(|l| l.starts_with(&start)).count()
}

/// La demande de place peut durer : un fichier posé pendant qu'elle attend, à une place libre ou sur un
/// segment périmé, n'est pas remplacé.
#[covers("COPY.SAFE.01")]
#[test]
fn a_file_put_while_room_is_asked_is_kept() {
    // Place libre : le manifeste d'une copie arrêtée.
    let h = hls(1, 2);
    let p = h.plan(&CopyChoice::default());
    let folder = h.stopped(&p, &fresh(&p.origin), 1);
    let mine = folder.join("master.m3u8");
    let budget = OnAllow(folder.clone(), |at: &Path| {
        if noted(at, "master.m3u8") == 1 && !at.join("master.m3u8").exists() {
            plant(at, "master.m3u8");
        }
    });
    let old = CopyTarget::Existing(folder.clone());
    let none = AtomicBool::new(false);
    let r = copy_with(&p, h.dest.path(), &old, 1, &budget, &none, &|_| {});
    witness(&mine);
    assert!(
        matches!(&r, Err(CopyError::Occupied { path, .. }) if *path == mine),
        "{r:?}"
    );

    // Segment périmé : son remplaçant est reçu.
    let h = hls(1, 2);
    let folder = h.run(&CopyChoice::default()).folder;
    h.serve(0, &h.served(0)[188..]);
    let name = "v1/seg-00001.ts";
    let done = AtomicBool::new(false);
    let budget = OnAllow(folder.clone(), |at: &Path| {
        if noted(at, name) == 2 && !done.swap(true, Ordering::SeqCst) {
            plant(at, name);
        }
    });
    let old = CopyTarget::Existing(folder.clone());
    let p = h.plan(&CopyChoice::default());
    let out = copy_with(&p, h.dest.path(), &old, 1, &budget, &none, &|_| {}).unwrap();
    let path = folder.join(name);
    witness(&path);
    assert_eq!(reasons(&out), [&MissingReason::Occupied { path }]);

    // Segment abîmé, que rien ne prouve : seul le fichier jugé est remplacé, pas celui posé depuis.
    let h = hls(1, 2);
    let folder = h.run(&CopyChoice::default()).folder;
    std::fs::write(folder.join(name), b"").unwrap();
    let done = AtomicBool::new(false);
    let budget = OnAllow(folder.clone(), |at: &Path| {
        if noted(at, name) == 2 && !done.swap(true, Ordering::SeqCst) {
            plant(at, name);
        }
    });
    let old = CopyTarget::Existing(folder.clone());
    let p = h.plan(&CopyChoice::default());
    let out = copy_with(&p, h.dest.path(), &old, 1, &budget, &none, &|_| {}).unwrap();
    let path = folder.join(name);
    witness(&path);
    assert_eq!(reasons(&out), [&MissingReason::Occupied { path }]);
    assert_eq!(out.repaired, 0);
}

/// Segment remplacé parce que le serveur l'a changé, puis copie arrêtée : la table en cours note sa
/// nouvelle taille, et il n'est pas dit abîmé.
#[covers("COPY.TABLE.01", "COPY.OPEN.01")]
#[test]
fn a_segment_replaced_before_a_stop_is_not_called_damaged() {
    let h = hls(1, 3);
    let one = h.run(&CopyChoice::default());
    h.serve(0, &h.served(0)[188..]);
    let old = CopyTarget::Existing(one.folder.clone());
    h.stopped(&h.plan(&CopyChoice::default()), &old, 1);
    assert!(!table(&one.folder).head.done);
    let now = std::fs::read(one.folder.join("v1/seg-00001.ts")).unwrap();
    assert_eq!(now, h.served(0));
    let (_, r) = opened(&one.manifest).expect("copie ouverte");
    let url = h.server.url(&h.fx.segment(0, 0));
    assert!(r.open(&ma_open::Location::Url(url)).is_ok());
}

/// Un segment abîmé reste cité à sa taille d'avant par la table d'une reprise : arrêtée là, la copie le dit
/// abîmé, et la relance suivante le répare.
#[covers("COPY.TABLE.01", "COPY.SAFE.01")]
#[test]
fn a_damaged_segment_stays_listed_at_its_size() {
    let h = hls(1, 3);
    let folder = h.run(&CopyChoice::default()).folder;
    plant(&folder, "v1/seg-00002.ts");
    let seen = std::sync::Mutex::new(None);
    let budget = OnPart::new(|_, at: &Path| {
        let t = table(at);
        if !t.head.done {
            seen.lock().unwrap().get_or_insert(t.entries);
        }
    });
    let (p, none) = (h.plan(&CopyChoice::default()), AtomicBool::new(false));
    let old = CopyTarget::Existing(folder.clone());
    // De quoi écrire après la table en cours.
    h.serve(2, &h.served(2)[188..]);
    copy_with(&p, h.dest.path(), &old, 1, &budget, &none, &|_| {}).unwrap();
    let seen = seen.into_inner().unwrap().expect("table en cours");
    let len = |e: &Entry| match e {
        Entry::Copied { len, .. } => Some(*len),
        _ => None,
    };
    let want = h.served(1).len() as u64;
    assert_eq!(len(&seen[1]), Some(want), "{seen:?}");
    let now = std::fs::read(folder.join("v1/seg-00002.ts")).unwrap();
    assert_eq!(now, h.served(1));
}

/// Le choix demandé tient dans le budget, pas son cumul avec celui de la copie : une copie neuve, qui
/// n'a que ce choix.
#[covers("COPY.RESUME.01")]
#[test]
fn a_union_over_budget_makes_a_new_copy() {
    let h = hls(2, 1);
    let first = h.run(&variants(&[0])).folder;
    let before = state(&first);
    let (c, none, url) = (client(), AtomicBool::new(false), h.url());
    let limits = PlanLimits {
        media_playlists: 1,
        ..PlanLimits::default()
    };
    let make = |choice: &TableChoice, names: Names| {
        let TableChoice::Hls(choice) = choice else {
            panic!("{choice:?}");
        };
        plan_hls_with(&c, &url, choice, names, true, &none, &limits)
    };
    let name = CopyName::new(&url, &CopyDate::parse("2026-12-30").unwrap());
    let go = |choice| {
        let choice = TableChoice::Hls(choice);
        launch(h.dest.path(), &url, &choice, &name, &make, &none)
    };
    let l = go(variants(&[1])).expect("lancement");
    assert_eq!(l.plan.choice, TableChoice::Hls(variants(&[1])));
    let out = ran(&l, h.dest.path());
    assert_ne!(out.folder, first);
    assert_eq!(state(&first), before);
    // Le choix lui-même hors budget : c'est l'erreur.
    let r = go(CopyChoice::default());
    let playlists = |c: &BudgetCause| *c == BudgetCause::Playlists;
    assert!(
        matches!(&r, Err(CopyError::ManifestBudget { cause, .. }) if playlists(cause)),
        "{r:?}"
    );
}

/// La copie la plus récente ne se complète pas : une plus ancienne, si.
#[covers("COPY.RESUME.01")]
#[test]
fn an_older_copy_is_tried_before_a_new_one() {
    let h = hls(2, 1);
    let path = h.fx.dir().join(h.fx.media(0));
    let text = std::fs::read_to_string(&path).unwrap();
    let first = h.run(&variants(&[0])).folder;
    std::fs::write(&path, text.replacen("#EXTINF", "# changé\n#EXTINF", 1)).unwrap();
    let second = h.run(&variants(&[0])).folder;
    assert_ne!(first, second);
    std::fs::write(&path, &text).unwrap();
    // Seule la variante 0 les distingue.
    let l = h.launch(&variants(&[1]));
    assert_eq!(l.target, CopyTarget::Existing(first));
    assert_eq!(l.plan.choice, TableChoice::Hls(variants(&[0, 1])));
}

/// Le dossier annoncé avant le lancement est celui que prend le lancement : neuf, repris, repris pour un
/// choix élargi, plus ancien, ou neuf parce que la variante gardée a changé. Rien n'est créé.
#[covers("COPY.PATH.01", "COPY.RESUME.01")]
#[test]
fn the_announced_folder_is_the_one_launched() {
    let h = hls(2, 1);
    let name = CopyName::new(&h.url(), &CopyDate::parse("2026-12-30").unwrap());
    let dest = std::fs::canonicalize(h.dest.path()).unwrap();
    let announced = |choice: &CopyChoice| {
        let (c, url, none) = (client(), h.url(), AtomicBool::new(false));
        // Comme la fenêtre de choix : sans sonder les segments.
        let make = |choice: &TableChoice, names: Names| match choice {
            TableChoice::Hls(h) => plan_hls(&c, &url, h, names, false, &none),
            TableChoice::Dash(_) => panic!("{choice:?}"),
        };
        folder(&dest, &h.plan(choice), &name, &make, &none)
    };
    let same = |choice: &CopyChoice, resumed: bool| {
        let before = std::fs::read_dir(&dest).unwrap().count();
        let told: Folder = announced(choice).expect("annonce");
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), before);
        let out = h.run(choice);
        assert_eq!((&told.path, told.resumed), (&out.folder, resumed));
        assert_eq!(told.path.file_name().unwrap(), told.name.as_str());
        out.folder
    };
    let path = h.fx.dir().join(h.fx.media(0));
    let text = std::fs::read_to_string(&path).unwrap();
    let (zero, one) = (variants(&[0]), variants(&[1]));
    let first = same(&zero, false);
    assert_eq!(same(&zero, true), first);
    std::fs::write(&path, text.replacen("#EXTINF", "# changé\n#EXTINF", 1)).unwrap();
    let second = same(&zero, false);
    std::fs::write(&path, &text).unwrap();
    assert_eq!(same(&one, true), first);
    std::fs::write(&path, text.replacen("#EXTINF", "# autre\n#EXTINF", 1)).unwrap();
    let third = same(&one, false);
    assert!(third != first && third != second);
    // Une playlist que le serveur ne rend plus : dit dès l'annonce.
    h.server.fault(&h.fx.media(1), Fault::Status(503));
    assert_eq!(lost(announced(&one)).0, third);
    // Choix vide (la fenêtre s'ouvre, et demande la liste) : la copie est annoncée sans second plan, où
    // la playlist perdue empêcherait tout.
    let from = h.server.requests().len();
    let told = announced(&variants(&[])).expect("annonce");
    assert_eq!((told.path, told.resumed), (third, true));
    let masters = h.gets(from).into_iter().filter(|p| p == "/master.m3u8");
    assert_eq!(masters.count(), 1);
}

/// La copie la plus récente a perdu sa playlist : une plus ancienne, qui n'en a pas besoin, est complétée.
#[covers("COPY.RESUME.01")]
#[test]
fn a_lost_playlist_does_not_hide_an_older_copy() {
    let h = hls(2, 1);
    let first = h.run(&variants(&[0])).folder;
    // Copie d'un autre choix, faite à part, plus récente.
    let apart = tempfile::tempdir().unwrap();
    let l = started(&h.url(), &TableChoice::Hls(variants(&[1])), apart.path());
    let made = ran(&l, apart.path()).folder;
    let second = first.with_file_name("autre");
    std::fs::rename(made, &second).unwrap();
    h.server.fault(&h.fx.media(1), Fault::Status(503));
    let l = h.launch(&variants(&[0]));
    assert_eq!(l.target, CopyTarget::Existing(first));
}

/// Un fichier de la copie que le système refuse un moment de lire n'est pas étranger pour autant.
#[covers("COPY.SAFE.01")]
#[test]
fn an_unreadable_file_is_not_called_foreign() {
    use std::os::unix::fs::PermissionsExt;
    let h = hls(1, 4);
    let p = h.plan(&CopyChoice::default());
    let folder = h.stopped(&p, &fresh(&p.origin), 2);
    let mine = folder.join("v1/seg-00001.ts");
    let allow = |mode| {
        std::fs::set_permissions(&mine, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o000);
    if std::fs::File::open(&mine).is_ok() {
        return; // Superutilisateur : aucun droit ne l'arrête.
    }
    h.stopped(&p, &CopyTarget::Existing(folder.clone()), 2);
    allow(0o644);
    let marked = table(&folder).entries.into_iter().any(
        |e| matches!(e, Entry::Absent { ref local, .. } if local.as_str() == "v1/seg-00001.ts"),
    );
    assert!(!marked);
    let out = again(&p, &folder, NO_LIMIT).expect("reprise");
    assert_eq!(reasons(&out), Vec::<&MissingReason>::new());
}
