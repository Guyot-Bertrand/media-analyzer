//! Espace de travail : dossier, cycle de vie des bases, verrou d'instance, nettoyage.
#![allow(clippy::assert_is_empty)]

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ma_core::Param;
use ma_store::{ReadLane, StoreError, StoreOptions, TempWorkspace, Workspace, work_dir_from};

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// Écrit une ligne et attend sa validation (base, `-wal` et `-shm` présents).
fn write_one(s: &ma_store::Store) {
    s.put_frames(1, 0, 4, vec![1; 4]).unwrap();
    s.flush().unwrap();
}

/// Dossier temporaire en 0700 : avec un umask 002, `tempdir()` donne 0775, que l'espace refuse si
/// le groupe primaire n'est pas privé (tests indépendants des comptes de la machine).
fn private_tempdir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
    d
}

#[allow(clippy::unnecessary_wraps)]
fn os(s: &str) -> Option<OsString> {
    Some(OsString::from(s))
}

#[test]
fn work_dir_precedence() {
    assert_eq!(
        work_dir_from(os("/w"), os("/x"), os("/h")),
        Some(PathBuf::from("/w"))
    );
    assert_eq!(
        work_dir_from(None, os("/x"), os("/h")),
        Some(PathBuf::from("/x/media-analyzer/work"))
    );
    assert_eq!(
        work_dir_from(None, None, os("/h")),
        Some(PathBuf::from("/h/.cache/media-analyzer/work"))
    );
    assert_eq!(work_dir_from(None, None, None), None);
    // Une variable vide équivaut à une variable absente.
    assert_eq!(
        work_dir_from(os(""), os(""), os("/h")),
        Some(PathBuf::from("/h/.cache/media-analyzer/work"))
    );
}

#[ma_trace::covers("SET.LOG.01")]
#[test]
fn store_is_created_in_the_chosen_dir() {
    let (a, b) = (private_tempdir(), private_tempdir());
    let (wa, _) = Workspace::open(a.path()).unwrap();
    let (wb, _) = Workspace::open(b.path()).unwrap();
    let (wa, wb) = (Arc::new(wa), Arc::new(wb));
    let sa = wa.create_store(StoreOptions::default()).unwrap();
    let sb = wb.create_store(StoreOptions::default()).unwrap();
    assert_eq!(sa.path().parent().unwrap(), a.path());
    assert_eq!(sb.path().parent().unwrap(), b.path());
    assert!(sa.path().exists() && sb.path().exists());
    let (na, nb) = (names(a.path()), names(b.path()));
    assert!(na.iter().all(|n| n.starts_with(wa.instance())), "{na:?}");
    assert!(nb.iter().all(|n| n.starts_with(wb.instance())), "{nb:?}");
    assert!(na.iter().all(|n| !nb.contains(n)));
}

#[ma_trace::covers("SET.WORK.01")]
#[test]
fn dropping_the_store_removes_its_files() {
    let d = private_tempdir();
    let (w, _) = Workspace::open(d.path()).unwrap();
    let w = Arc::new(w);
    let lock = format!("{}.lock", w.instance());
    let store = w.create_store(StoreOptions::default()).unwrap();
    write_one(&store);
    assert!(names(d.path()).len() >= 2);
    drop(store);
    assert_eq!(names(d.path()), vec![lock]);
    drop(w);
    assert!(names(d.path()).is_empty());
}

#[ma_trace::covers("SET.WORK.01")]
#[test]
fn discard_removes_files_while_still_referenced() {
    let d = private_tempdir();
    let (w, _) = Workspace::open(d.path()).unwrap();
    let w = Arc::new(w);
    let store = w.create_store(StoreOptions::default()).unwrap();
    write_one(&store);
    let clone = Arc::clone(&store);
    store.discard();
    assert_eq!(names(d.path()), vec![format!("{}.lock", w.instance())]);
    assert!(matches!(clone.frame_row(1, 0), Err(StoreError::Discarded)));
    store.discard(); // idempotent
}

/// Enfant tué puis attendu à la destruction, même si le test échoue.
struct ChildGuard(Child);

impl ChildGuard {
    fn id(&self) -> u32 {
        self.0.id()
    }
    fn kill(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill();
    }
}

fn spawn_child(dir: &Path) -> ChildGuard {
    let mut child = ChildGuard(
        Command::new(std::env::current_exe().unwrap())
            .args(["child_holds_a_base", "--ignored", "--exact", "--nocapture"])
            .env("MA_TEST_WORKDIR", dir)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let out = child.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            // Avec `--test-threads=1`, « READY » peut suivre le préfixe de libtest sur la ligne.
            if let Some(i) = line.find("READY ") {
                let _ = tx.send(line[i + 6..].trim().to_owned());
                return;
            }
        }
    });
    let inst = match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(inst) => inst,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            panic!("l'enfant n'a pas annoncé « READY » en 30 s")
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            panic!("l'enfant a fermé sa sortie sans annoncer « READY »")
        }
    };
    assert!(dir.join(format!("{inst}.lock")).exists());
    child
}

fn child_files(dir: &Path, child: &ChildGuard) -> Vec<String> {
    let prefix = format!("ma-{}-", child.id());
    names(dir)
        .into_iter()
        .filter(|n| n.starts_with(&prefix))
        .collect()
}

/// Enfant : prend un espace, crée une base, écrit, puis attend d'être tué.
#[test]
#[ignore = "lancé par les tests de nettoyage dans un processus enfant"]
fn child_holds_a_base() {
    let dir = PathBuf::from(std::env::var_os("MA_TEST_WORKDIR").unwrap());
    let (w, _) = Workspace::open(&dir).unwrap();
    let w = Arc::new(w);
    let store = w.create_store(StoreOptions::default()).unwrap();
    write_one(&store);
    println!("READY {}", w.instance());
    std::thread::sleep(Duration::from_secs(120));
}

#[ma_trace::covers("SET.WORK.01")]
#[test]
fn stale_base_of_killed_instance_is_removed_at_startup() {
    let d = private_tempdir();
    let mut child = spawn_child(d.path());
    let before = child_files(d.path(), &child);
    assert!(before.iter().any(|n| n.ends_with(".sqlite")), "{before:?}");
    child.kill();
    // Une base orpheline d'un verrou disparu est aussi supprimée.
    fs::write(d.path().join("ma-4242-00ff-0.sqlite"), b"x").unwrap();
    let (w, report) = Workspace::open(d.path()).unwrap();
    assert_eq!(report.kept_live, 0);
    for f in &before {
        assert!(
            report
                .removed
                .iter()
                .any(|p| p.file_name().unwrap().to_string_lossy() == *f),
            "{f} absent de removed : {:?}",
            report.removed
        );
    }
    assert!(
        report
            .removed
            .iter()
            .any(|p| p.ends_with("ma-4242-00ff-0.sqlite"))
    );
    assert!(child_files(d.path(), &child).is_empty());
    assert_eq!(names(d.path()), vec![format!("{}.lock", w.instance())]);
}

/// Instance tuée pendant le passage de sa base en WAL (création) : SQLite y laisse un journal
/// d'annulation (`-journal`), supprimé au démarrage suivant avec le reste (M7, Tâche 12 : vu
/// dans `workspace.e2e.ts`).
#[ma_trace::covers("SET.WORK.01")]
#[test]
fn rollback_journal_of_killed_instance_is_removed_at_startup() {
    let d = private_tempdir();
    let mut child = spawn_child(d.path());
    let base = child_files(d.path(), &child)
        .into_iter()
        .find(|n| n.ends_with(".sqlite"))
        .expect("base de l'enfant");
    child.kill();
    let journal = format!("{base}-journal");
    fs::write(d.path().join(&journal), b"x").unwrap();
    let (w, report) = Workspace::open(d.path()).unwrap();
    assert!(
        report.removed.iter().any(|p| p.ends_with(&journal)),
        "{journal} absent de removed : {:?}",
        report.removed
    );
    assert!(child_files(d.path(), &child).is_empty());
    assert_eq!(names(d.path()), vec![format!("{}.lock", w.instance())]);
}

#[ma_trace::covers("SET.WORK.01")]
#[test]
fn live_instance_base_is_kept() {
    let d = private_tempdir();
    let mut child = spawn_child(d.path());
    let before = child_files(d.path(), &child);
    let (w, report) = Workspace::open(d.path()).unwrap();
    assert_eq!(report.kept_live, 1);
    assert!(report.removed.is_empty(), "{:?}", report.removed);
    assert_eq!(child_files(d.path(), &child), before);
    child.kill();
    drop(w);
}

#[test]
fn foreign_files_are_never_deleted() {
    let d = private_tempdir();
    for n in [
        "README.txt",
        "ma-foo.sqlite",
        "ma-1-zz.lock",
        "ma-1-ab.lock.bak",
        "ma-1-ab-x.sqlite",
        "autre.sqlite-wal",
    ] {
        fs::write(d.path().join(n), b"x").unwrap();
    }
    let before = names(d.path());
    let (w, report) = Workspace::open(d.path()).unwrap();
    assert!(report.removed.is_empty(), "{:?}", report.removed);
    let mut after = names(d.path());
    after.retain(|n| *n != format!("{}.lock", w.instance()));
    assert_eq!(after, before);
}

#[test]
fn two_workspaces_in_one_process_are_two_instances() {
    let d = private_tempdir();
    let (a, _) = Workspace::open(d.path()).unwrap();
    let (b, rb) = Workspace::open(d.path()).unwrap();
    assert_ne!(a.instance(), b.instance());
    assert_eq!(rb.kept_live, 1, "le verrou de A est tenu");
    assert!(rb.removed.is_empty());
    let (a, b) = (Arc::new(a), Arc::new(b));
    let sa = a.create_store(StoreOptions::default()).unwrap();
    let sb = b.create_store(StoreOptions::default()).unwrap();
    assert_ne!(sa.path(), sb.path());
    assert!(sa.path().exists() && sb.path().exists());
}

#[test]
fn bases_of_one_workspace_are_numbered() {
    let w = Arc::new(Workspace::temporary().unwrap());
    let dir = w.dir().to_owned();
    let s1 = w.create_store(StoreOptions::default()).unwrap();
    let s2 = w.create_store(StoreOptions::default()).unwrap();
    assert!(s1.path().to_string_lossy().ends_with("-0.sqlite"));
    assert!(s2.path().to_string_lossy().ends_with("-1.sqlite"));
    drop((s1, s2, w));
    assert!(!dir.exists(), "le dossier temporaire est supprimé");
}

#[ma_trace::covers("SET.WORK.01")]
#[test]
fn unwritable_workspace_is_an_error() {
    let d = private_tempdir();
    let dir = d.path().join("ro");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    // Le dossier de travail lui-même n'existe pas et ne peut être créé dans un dossier en lecture seule.
    let res = Workspace::open(&dir.join("work"));
    let in_root = fs::File::create(dir.join("probe")).is_ok();
    if in_root {
        eprintln!("exécuté en root : cas accès refusé non vérifiable");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    assert!(matches!(res, Err(StoreError::Io(_))), "{res:?}");
    // Dossier existant mais en lecture seule : le verrou ne peut être créé.
    assert!(matches!(Workspace::open(&dir), Err(StoreError::Io(_))));
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn remote_work_dir_falls_back_with_a_message() {
    let (remote, fallback) = (private_tempdir(), private_tempdir());
    fs::set_permissions(fallback.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let fb = fallback.path().join("work");
    let probe_dir = remote.path().to_owned();
    let (w, report) =
        Workspace::open_with_fs(remote.path(), &|p: &Path| p.starts_with(&probe_dir), &fb).unwrap();
    assert_eq!(w.dir(), fb);
    assert!(
        names(remote.path()).is_empty(),
        "rien dans le dossier réseau"
    );
    assert_eq!(report.messages.len(), 1);
    assert_eq!(report.messages[0].id, "store-workdir-remote");
    assert_eq!(
        report.messages[0].params,
        vec![
            (
                "dir",
                Param::Text(remote.path().to_string_lossy().into_owned())
            ),
            ("fallback", Param::Text(fb.to_string_lossy().into_owned())),
        ]
    );
    // Les messages restent consultables sur l'espace (utile à `shared_workspace`).
    assert_eq!(w.startup_messages(), &report.messages[..]);
    // Le dossier de repli est privé : 0700 sur lui et son parent.
    for p in [fb.as_path(), fb.parent().unwrap()] {
        assert_eq!(fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o700);
    }
    // Dossier local : pas de repli, pas de message.
    let (w2, report2) = Workspace::open_with_fs(remote.path(), &|_: &Path| false, &fb).unwrap();
    assert_eq!(w2.dir(), remote.path());
    assert!(report2.messages.is_empty());
}

#[test]
fn remote_filesystem_types_are_recognised() {
    use ma_store::is_remote_fs_type;
    for t in [0x6969, 0x517B, 0xFF53_4D42, 0xFE53_4D42, 0x6573_5546] {
        assert!(is_remote_fs_type(t), "{t:#x}");
    }
    for t in [0xEF53, 0x0102_1994, 0x5846_5342, 0x9123_683E] {
        assert!(!is_remote_fs_type(t), "{t:#x}");
    }
}

#[test]
fn default_work_dir_is_resolved_and_local_fs_is_detected() {
    // `/tmp` ou le dossier courant : un système de fichiers local, jamais « distant ».
    let d = private_tempdir();
    assert!(!ma_store::path_is_on_remote_fs(d.path()));
    let any_set = ["MA_WORK_DIR", "XDG_CACHE_HOME", "HOME"]
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|x| !x.is_empty()));
    assert_eq!(ma_store::default_work_dir().is_some(), any_set);
}

#[ma_trace::covers("SET.WORK.01")]
#[test]
fn shared_workspace_lock_is_removed_on_release() {
    // Processus enfant : MA_WORK_DIR fixé, espace partagé pris puis libéré normalement.
    let d = private_tempdir();
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["child_shared", "--ignored", "--exact", "--nocapture"])
        .env("MA_WORK_DIR", d.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("SHARED-OK"));
    assert!(names(d.path()).is_empty(), "{:?}", names(d.path()));
}

#[test]
#[ignore = "lancé par shared_workspace_lock_is_removed_on_release"]
fn child_shared() {
    let (w, _) = ma_store::shared_workspace().unwrap();
    assert!(Arc::ptr_eq(&w, &ma_store::shared_workspace().unwrap().0));
    let s = w.create_store(StoreOptions::default()).unwrap();
    drop(s);
    let first = w.instance().to_owned();
    drop(w);
    ma_store::release_shared_workspace();
    // Après la libération : une nouvelle instance, un nouveau verrou, des bases utilisables.
    let (w2, _) = ma_store::shared_workspace().unwrap();
    assert_ne!(w2.instance(), first);
    let s2 = w2.create_store(StoreOptions::default()).unwrap();
    write_one(&s2);
    drop((s2, w2));
    ma_store::release_shared_workspace();
    ma_store::release_shared_workspace(); // idempotent
    println!("SHARED-OK");
}

fn mode(p: &Path) -> u32 {
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn locks_and_bases_are_private() {
    let d = private_tempdir();
    let (w, _) = Workspace::open(d.path()).unwrap();
    let w = Arc::new(w);
    let s = w.create_store(StoreOptions::default()).unwrap();
    write_one(&s);
    let mut seen = 0;
    for n in names(d.path()) {
        assert_eq!(mode(&d.path().join(&n)) & 0o077, 0, "{n}");
        seen += 1;
    }
    assert!(
        seen >= 3,
        "verrou, base et journal attendus : {:?}",
        names(d.path())
    );
}

fn fallback_result(fallback: &Path) -> Result<(), StoreError> {
    let remote = private_tempdir();
    let probe = remote.path().to_owned();
    Workspace::open_with_fs(remote.path(), &|p: &Path| p.starts_with(&probe), fallback).map(|_| ())
}

fn reason_of(m: &ma_core::Message) -> String {
    m.params
        .iter()
        .find_map(|(k, v)| match (*k, v) {
            ("reason", Param::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .unwrap()
}

fn unsafe_reason(r: Result<(), StoreError>) -> String {
    match r {
        Err(StoreError::UnsafeWorkDir(m)) => {
            assert_eq!(m.id, "store-workdir-unsafe");
            reason_of(&m)
        }
        other => panic!("refus attendu : {other:?}"),
    }
}

#[test]
fn fallback_dir_that_is_a_symlink_is_refused() {
    let t = private_tempdir();
    let real = t.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
    // Parent en lien symbolique.
    std::os::unix::fs::symlink(&real, t.path().join("par")).unwrap();
    assert_eq!(
        unsafe_reason(fallback_result(&t.path().join("par/work"))),
        "symlink"
    );
    // `work` lui-même en lien symbolique.
    let par2 = t.path().join("par2");
    fs::create_dir(&par2).unwrap();
    fs::set_permissions(&par2, fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(&real, par2.join("work")).unwrap();
    assert_eq!(
        unsafe_reason(fallback_result(&par2.join("work"))),
        "symlink"
    );
    assert!(
        fs::read_dir(&real).unwrap().next().is_none(),
        "rien créé dans la cible du lien"
    );
}

#[test]
fn fallback_dir_with_open_permissions_is_refused() {
    let t = private_tempdir();
    let par = t.path().join("par");
    fs::create_dir(&par).unwrap();
    fs::set_permissions(&par, fs::Permissions::from_mode(0o700)).unwrap();
    let work = par.join("work");
    fs::create_dir(&work).unwrap();
    fs::set_permissions(&work, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(unsafe_reason(fallback_result(&work)), "mode");
    fs::set_permissions(&work, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&par, fs::Permissions::from_mode(0o750)).unwrap();
    assert_eq!(unsafe_reason(fallback_result(&work)), "mode");
}

fn local_result(dir: &Path) -> Result<(), StoreError> {
    let fb = private_tempdir();
    Workspace::open_with_fs(dir, &|_: &Path| false, &fb.path().join("work")).map(|_| ())
}

#[ma_trace::covers("SET.WORK.01")]
#[test]
fn local_work_dir_writable_by_others_is_refused() {
    let t = private_tempdir();
    let work = t.path().join("work");
    fs::create_dir(&work).unwrap();
    // 0775 (groupe privé ou partagé) : voir les tests unitaires de `main_dir_mode_ok`.
    for m in [0o777, 0o757] {
        fs::set_permissions(&work, fs::Permissions::from_mode(m)).unwrap();
        assert_eq!(unsafe_reason(local_result(&work)), "mode", "{m:o}");
        assert!(names(&work).is_empty(), "rien créé dans un dossier refusé");
    }
    // Droits jamais corrigés en silence.
    assert_eq!(mode(&work), 0o757);
}

#[ma_trace::covers("SET.WORK.01")]
#[test]
fn local_work_dir_of_the_user_in_0755_is_accepted() {
    let t = private_tempdir();
    let work = t.path().join("work");
    fs::create_dir(&work).unwrap();
    fs::set_permissions(&work, fs::Permissions::from_mode(0o755)).unwrap();
    let (w, report) =
        Workspace::open_with_fs(&work, &|_: &Path| false, &t.path().join("fb")).unwrap();
    assert_eq!(w.dir(), work);
    assert!(report.messages.is_empty());
    // Dossier créé par l'espace lui-même (absent au départ) : accepté aussi.
    let fresh = t.path().join("a/b/work");
    let (w2, _) = Workspace::open_with_fs(&fresh, &|_: &Path| false, &t.path().join("fb")).unwrap();
    assert_eq!(w2.dir(), fresh);
    for p in ["a", "a/b", "a/b/work"] {
        assert_eq!(mode(&t.path().join(p)), 0o700, "{p} créé en 0700");
    }
}

#[ma_trace::covers("SET.WORK.01")]
#[test]
fn local_work_dir_that_is_a_symlink_is_refused() {
    let t = private_tempdir();
    let real = t.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
    let link = t.path().join("work");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(unsafe_reason(local_result(&link)), "symlink");
    // Avec un `/` final, `lstat` suivrait le lien : le chemin est normalisé avant la vérification.
    let mut slash = link.clone().into_os_string();
    slash.push("/");
    assert_eq!(unsafe_reason(local_result(Path::new(&slash))), "symlink");
    slash.push("/");
    assert_eq!(unsafe_reason(local_result(Path::new(&slash))), "symlink");
    assert!(names(&real).is_empty(), "rien créé dans la cible du lien");
}

#[test]
fn remote_work_dir_is_not_created_when_remote() {
    let t = private_tempdir();
    // Repli hors de `t` : seul le dossier principal est « distant ».
    let fb_root = private_tempdir();
    let fb = fb_root.path().join("fb/work");
    let target = t.path().join("net/a/b");
    let probe_root = t.path().to_owned();
    let (_w, rep) =
        Workspace::open_with_fs(&target, &|p: &Path| p.starts_with(&probe_root), &fb).unwrap();
    assert_eq!(rep.messages.len(), 1);
    assert!(
        !t.path().join("net").exists(),
        "aucun dossier créé sur le réseau"
    );
}

#[test]
fn store_accessors_and_discard_failures() {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w.create_store(StoreOptions::default()).unwrap();
    assert!(Arc::ptr_eq(s.workspace(), &w));
    assert!(format!("{s:?}").contains("Store"));
    assert!(!s.is_discarded());
    // Un dossier à la place de la base : la suppression échoue, l'échec est compté.
    let path = s.path().to_owned();
    s.discard();
    assert!(s.is_discarded());
    assert_eq!(s.remove_failures(), 0);
    let s2 = w.create_store(StoreOptions::default()).unwrap();
    let p2 = s2.path().to_owned();
    write_one(&s2);
    // Les fichiers sont déjà ouverts par SQLite : on les remplace après fermeture seulement.
    fs::remove_file(&p2).unwrap();
    fs::create_dir(&p2).unwrap();
    s2.discard();
    assert_eq!(s2.remove_failures(), 1);
    fs::remove_dir(&p2).unwrap();
    assert!(!path.exists());
}

#[test]
fn error_messages_are_readable() {
    assert_eq!(StoreError::Discarded.to_string(), "base supprimée");
    assert_eq!(StoreError::WriterStopped.to_string(), "écrivain arrêté");
    assert!(
        StoreError::SearchUnavailable
            .to_string()
            .contains("plein texte")
    );
    let io: StoreError = std::io::Error::other("x").into();
    assert!(io.to_string().starts_with("e/s"));
}

#[test]
fn shared_workspace_without_any_directory_is_an_error() {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["child_shared_no_env", "--ignored", "--exact", "--nocapture"])
        .env_remove("MA_WORK_DIR")
        .env_remove("XDG_CACHE_HOME")
        .env_remove("HOME")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
#[ignore = "lancé par shared_workspace_without_any_directory_is_an_error"]
fn child_shared_no_env() {
    assert!(matches!(
        ma_store::shared_workspace(),
        Err(StoreError::Io(_))
    ));
}

/// Une requête de 5 s sur chaque voie de lecture : `discard` l'interrompt (pré-vol F4). La voie
/// de navigation aussi : sans cela, `Lane::close` attendait la fin de sa lecture (boucle sans
/// borne sur le fil `ma-reaper`, mineur de revue de M5).
#[test]
fn discard_interrupts_a_long_query() {
    for lane in [ReadLane::Query, ReadLane::Analysis, ReadLane::Nav] {
        let w = Arc::new(Workspace::temporary().unwrap());
        let s = w.create_store(StoreOptions::default()).unwrap();
        let before = s.lane_reads(lane);
        let q = {
            let s = Arc::clone(&s);
            std::thread::spawn(move || {
                let t0 = Instant::now();
                (s.sleep_on(lane, 5_000), t0.elapsed())
            })
        };
        // La requête est commencée (lecture comptée), puis 50 ms passent.
        let t0 = Instant::now();
        while s.lane_reads(lane) == before {
            assert!(
                t0.elapsed() < Duration::from_secs(5),
                "{lane:?} : requête jamais lancée"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(50));
        let t0 = Instant::now();
        s.discard();
        let took = t0.elapsed();
        let (r, ran) = q.join().unwrap();
        assert!(
            took < Duration::from_millis(100),
            "{lane:?} : discard {took:?}"
        );
        assert!(matches!(r, Err(StoreError::Discarded)), "{lane:?} : {r:?}");
        assert!(
            ran < Duration::from_secs(1),
            "{lane:?} : requête non interrompue : {ran:?}"
        );
    }
}

/// Dossier principal et repli tous deux « distants » : refus, sans rien créer.
#[test]
fn remote_fallback_is_refused() {
    let t = private_tempdir();
    let fb = t.path().join("fb/work");
    let r = Workspace::open_with_fs(&t.path().join("work"), &|_: &Path| true, &fb);
    match r {
        Err(StoreError::UnsafeWorkDir(m)) => {
            assert_eq!(m.id, "store-workdir-fallback-remote");
            assert_eq!(
                m.params,
                vec![("dir", Param::Text(fb.to_string_lossy().into_owned()))]
            );
        }
        other => panic!("refus attendu : {other:?}"),
    }
    assert!(
        names(t.path()).is_empty(),
        "rien créé : {:?}",
        names(t.path())
    );
}

/// Une base orpheline dans chacun des deux dossiers : toutes deux supprimées, que l'espace
/// s'ouvre sur le dossier principal ou sur le repli.
#[test]
fn cleanup_covers_main_and_fallback() {
    let (main_root, fb_root) = (private_tempdir(), private_tempdir());
    let main = main_root.path().join("work");
    let fb = fb_root.path().join("work");
    for d in [&main, &fb] {
        fs::create_dir(d).unwrap();
        fs::set_permissions(d, fs::Permissions::from_mode(0o700)).unwrap();
    }
    for remote_main in [false, true] {
        let orphans = [main.join("ma-1-ab-0.sqlite"), fb.join("ma-2-cd-0.sqlite")];
        for o in &orphans {
            fs::write(o, b"").unwrap();
        }
        let probe = main.clone();
        let (w, report) =
            Workspace::open_with_fs(&main, &|p: &Path| remote_main && p.starts_with(&probe), &fb)
                .unwrap();
        assert_eq!(w.dir(), if remote_main { &fb } else { &main });
        for o in &orphans {
            assert!(
                report.removed.contains(o),
                "{remote_main} : {:?}",
                report.removed
            );
            assert!(!o.exists());
        }
        assert!(report.failed.is_empty(), "{:?}", report.failed);
    }
    // L'autre dossier existe mais n'est pas sûr (repli en 0755) : non nettoyé, et signalé.
    fs::set_permissions(&fb, fs::Permissions::from_mode(0o755)).unwrap();
    let orphan = fb.join("ma-3-ef-0.sqlite");
    fs::write(&orphan, b"").unwrap();
    let (_w, report) = Workspace::open_with_fs(&main, &|_: &Path| false, &fb).unwrap();
    assert!(orphan.exists(), "dossier refusé : jamais touché");
    assert_eq!(report.unsafe_dirs, vec![fb.clone()]);
    assert!(report.refused.is_empty(), "{:?}", report.refused);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    // Absent : rien à signaler.
    let absent = fb_root.path().join("absent");
    let (_w, report) = Workspace::open_with_fs(&main, &|_: &Path| false, &absent).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert!(report.refused.is_empty(), "{:?}", report.refused);
    assert!(report.unsafe_dirs.is_empty(), "{:?}", report.unsafe_dirs);
}

/// Un ancêtre inscriptible par les autres sans bit sticky : refus (`ancestor`) ; avec le bit
/// sticky (comme `/tmp`) : accepté.
#[test]
fn ancestor_writable_by_others_is_refused() {
    let t = private_tempdir();
    let par = t.path().join("par");
    fs::create_dir(&par).unwrap();
    fs::set_permissions(&par, fs::Permissions::from_mode(0o777)).unwrap();
    let work = par.join("work");
    match local_result(&work) {
        Err(StoreError::UnsafeWorkDir(m)) => {
            assert_eq!(m.id, "store-workdir-unsafe");
            assert_eq!(reason_of(&m), "ancestor");
            assert!(
                m.params
                    .contains(&("dir", Param::Text(par.to_string_lossy().into_owned())))
            );
        }
        other => panic!("refus attendu : {other:?}"),
    }
    fs::set_permissions(&par, fs::Permissions::from_mode(0o1777)).unwrap();
    local_result(&work).unwrap();
    fs::set_permissions(&par, fs::Permissions::from_mode(0o700)).unwrap();
}

/// Dossier renommé puis recréé après l'ouverture : `create_store` refuse (`replaced`).
#[test]
fn replaced_directory_is_detected() {
    let t = private_tempdir();
    let work = t.path().join("work");
    let (w, _) = Workspace::open_with_fs(&work, &|_: &Path| false, &t.path().join("fb")).unwrap();
    let w = Arc::new(w);
    drop(w.create_store(StoreOptions::default()).unwrap());
    fs::rename(&work, t.path().join("old")).unwrap();
    fs::create_dir(&work).unwrap();
    fs::set_permissions(&work, fs::Permissions::from_mode(0o700)).unwrap();
    let r = w.create_store(StoreOptions::default()).map(|_| ());
    assert_eq!(unsafe_reason(r), "replaced");
    assert!(names(&work).is_empty(), "rien créé : {:?}", names(&work));
}

#[test]
fn shared_workspace_returns_the_report_once() {
    let d = private_tempdir();
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["child_shared_report", "--ignored", "--exact", "--nocapture"])
        .env("MA_WORK_DIR", d.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("REPORT-OK"));
}

#[test]
#[ignore = "lancé par shared_workspace_returns_the_report_once"]
fn child_shared_report() {
    let (w, report) = ma_store::shared_workspace().unwrap();
    assert!(report.is_some(), "rapport à la 1re ouverture");
    let (w2, again) = ma_store::shared_workspace().unwrap();
    assert!(Arc::ptr_eq(&w, &w2));
    assert!(again.is_none(), "rapport rendu une seule fois");
    drop((w, w2));
    ma_store::release_shared_workspace();
    // Nouvelle ouverture après la libération : nouveau rapport.
    let (w3, report) = ma_store::shared_workspace().unwrap();
    assert!(report.is_some());
    drop(w3);
    ma_store::release_shared_workspace();
    println!("REPORT-OK");
}

/// Causes distinctes du nettoyage : l'autre dossier en 0000 (accès refusé) ou non sûr
/// (refusé), un verrou illisible (un dossier porte son nom), une base non supprimable (un
/// dossier non vide porte son nom). Sauté sous root, qui lit un dossier en 0000.
#[test]
fn cleanup_report_distinguishes_refused_unreadable_and_failed() {
    if rustix::process::geteuid().is_root() {
        eprintln!("sauté : root lit un dossier en 0000 (accès jamais refusé)");
        return;
    }
    let (main_root, fb_root) = (private_tempdir(), private_tempdir());
    let main = main_root.path().join("work");
    let fb = fb_root.path().join("work");
    fs::create_dir(&main).unwrap();
    fs::set_permissions(&main, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(&fb).unwrap();
    fs::set_permissions(&fb, fs::Permissions::from_mode(0o000)).unwrap();
    let _restore = Restore0700(fb.clone());
    let lock = main.join("ma-1-ab.lock");
    fs::create_dir(&lock).unwrap();
    let base = main.join("ma-2-cd-0.sqlite");
    fs::create_dir(&base).unwrap();
    fs::write(base.join("x"), b"").unwrap();
    let (_w, report) = Workspace::open_with_fs(&main, &|_: &Path| false, &fb).unwrap();
    fs::set_permissions(&fb, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(report.refused, vec![fb.clone()], "accès refusé");
    assert!(report.unsafe_dirs.is_empty(), "{:?}", report.unsafe_dirs);
    assert_eq!(report.unreadable, vec![lock], "verrou illisible");
    assert_eq!(report.failed, vec![base], "suppression en échec");
    // L'autre dossier existe mais n'est pas sûr (0755) : catégorie à part, jamais touché.
    fs::set_permissions(&fb, fs::Permissions::from_mode(0o755)).unwrap();
    let (_w, report) = Workspace::open_with_fs(&main, &|_: &Path| false, &fb).unwrap();
    assert_eq!(report.unsafe_dirs, vec![fb.clone()]);
    assert!(report.refused.is_empty(), "{:?}", report.refused);
}

/// Remet un dossier en 0700 à la sortie du test, même en échec (le dossier temporaire se
/// supprime alors).
struct Restore0700(PathBuf);

impl Drop for Restore0700 {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
    }
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn downloads_counted_and_emptied() {
    let d = private_tempdir();
    let (ws, _) = Workspace::open(d.path()).unwrap();
    let before = ws.usage().unwrap();
    let dl = ws.downloads_dir().unwrap();
    assert_eq!(dl, d.path().join("downloads"));
    assert_eq!(mode(&dl) & 0o777, 0o700);
    fs::write(dl.join("a.ts"), vec![0u8; 1 << 20]).unwrap();
    // Arborescence d'une copie HLS (Tâche 9c) : comptée aussi.
    fs::create_dir_all(dl.join("h/p")).unwrap();
    fs::write(dl.join("h/p/s.ts"), vec![0u8; 1000]).unwrap();
    let after = ws.usage().unwrap();
    assert_eq!(after.used_bytes - before.used_bytes, (1 << 20) + 1000);
    assert_eq!(
        after.instance_bytes - before.instance_bytes,
        (1 << 20) + 1000
    );
    // Fichier en cours de validation (lien dur, `.part` pas encore retiré) : compté une fois.
    fs::hard_link(dl.join("a.ts"), dl.join("h/a.ts")).unwrap();
    let linked = ws.usage().unwrap();
    assert_eq!(linked.used_bytes, after.used_bytes);
    assert_eq!(linked.instance_bytes, after.instance_bytes);
    ws.empty().unwrap();
    assert!(names(&dl).is_empty(), "{:?}", names(&dl));
    assert_eq!(ws.usage().unwrap().used_bytes, before.used_bytes);
    // Dossier remplacé par un lien : refusé, rien n'est suivi.
    fs::remove_dir(&dl).unwrap();
    let elsewhere = private_tempdir();
    std::os::unix::fs::symlink(elsewhere.path(), &dl).unwrap();
    assert!(ws.downloads_dir().is_err());
    fs::write(elsewhere.path().join("x"), b"x").unwrap();
    ws.empty().unwrap();
    assert!(elsewhere.path().join("x").exists());
}

/// Fichier téléchargé `a.ts`, arborescence d'une copie HLS et base ouverte dans `ws`.
fn fill(ws: &Arc<Workspace>) -> Arc<ma_store::Store> {
    let dl = ws.downloads_dir().unwrap();
    fs::write(dl.join("a.ts"), b"a").unwrap();
    fs::create_dir_all(dl.join("h/p")).unwrap();
    fs::write(dl.join("h/p/s.ts"), b"s").unwrap();
    ws.create_store(StoreOptions::default()).unwrap()
}

/// Un espace temporaire (tests) disparaît avec ses téléchargements ; un lien posé dedans n'est
/// pas suivi.
#[test]
fn temporary_dir_is_removed_with_its_downloads() {
    let outside = private_tempdir();
    fs::write(outside.path().join("garde.ts"), b"x").unwrap();
    let ws = Arc::new(Workspace::temporary().unwrap());
    let dir = ws.dir().to_owned();
    drop(fill(&ws));
    std::os::unix::fs::symlink(outside.path(), dir.join("downloads/lien")).unwrap();
    drop(ws);
    assert!(!dir.exists(), "{:?}", names(&dir));
    assert_eq!(names(outside.path()), ["garde.ts"]);
}

/// [`TempWorkspace`] : dossier supprimé à la fin du test, même si un fil détaché tient encore
/// l'espace (le processus peut finir avant lui), même si le test échoue.
#[test]
fn temp_workspace_is_removed_while_still_held_and_on_panic() {
    let ws = TempWorkspace::new().unwrap();
    let dir = ws.dir().to_owned();
    let store = fill(&ws);
    let held = Arc::clone(&ws);
    let failed = std::thread::spawn(move || {
        let _ws = ws;
        panic!("échec voulu");
    })
    .join();
    assert!(failed.is_err());
    assert!(!dir.exists(), "{:?}", names(&dir));
    // Le détenteur restant ne recrée rien.
    assert!(held.downloads_dir().is_err());
    drop((store, held));
    assert!(!dir.exists());
}

/// Un fichier téléchargé dans l'espace de travail du produit survit à la fin de l'instance et au
/// démarrage de la suivante : seul « Vider » le supprime.
#[ma_trace::covers("NET.DL.01")]
#[test]
fn downloads_survive_the_end_of_an_instance() {
    let d = private_tempdir();
    let (ws, _) = Workspace::open(d.path()).unwrap();
    let ws = Arc::new(ws);
    drop(fill(&ws));
    drop(ws);
    let (ws, _) = Workspace::open(d.path()).unwrap();
    let dl = d.path().join("downloads");
    assert_eq!(fs::read(dl.join("a.ts")).unwrap(), b"a");
    assert_eq!(fs::read(dl.join("h/p/s.ts")).unwrap(), b"s");
    ws.empty().unwrap();
    assert!(names(&dl).is_empty(), "{:?}", names(&dl));
}
