use std::fs;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::symlink;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use ma_trace::covers;
use tempfile::TempDir;

use super::*;

const BOTH: [Confinement; 2] = [Confinement::Kernel, Confinement::Walk];

impl CopyDir {
    /// Impose le moyen de confinement.
    fn with(mut self, how: Confinement) -> CopyDir {
        self.how = how;
        self
    }

    /// Appelle `hook` entre le contrôle d'un emplacement et son usage.
    fn hooked(mut self, hook: impl Fn() + Send + Sync + 'static) -> CopyDir {
        self.hook = Some(Box::new(hook));
        self
    }
}

/// Une copie et, à côté d'elle, un dossier témoin où rien ne doit changer.
struct Place {
    tmp: TempDir,
    how: Confinement,
}

impl Place {
    fn new(how: Confinement) -> Place {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("copie")).unwrap();
        fs::create_dir(tmp.path().join("temoin")).unwrap();
        fs::write(tmp.path().join("temoin/x.ts"), "témoin").unwrap();
        Place { tmp, how }
    }

    fn copy(&self) -> PathBuf {
        self.tmp.path().join("copie")
    }

    fn witness(&self) -> PathBuf {
        self.tmp.path().join("temoin")
    }

    fn open(&self) -> CopyDir {
        CopyDir::open(&self.copy()).unwrap().with(self.how)
    }

    /// État du témoin : noms, contenus, dates, inœuds.
    fn state(&self) -> Vec<(PathBuf, Vec<u8>, [i64; 4], u64)> {
        let dir = self.witness();
        let mut paths: Vec<PathBuf> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        paths.sort();
        paths.push(dir);
        paths
            .into_iter()
            .map(|p| {
                let m = fs::symlink_metadata(&p).unwrap();
                let dates = [m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()];
                let bytes = if m.is_file() {
                    fs::read(&p).unwrap()
                } else {
                    Vec::new()
                };
                (p, bytes, dates, m.ino())
            })
            .collect()
    }
}

fn name(s: &str) -> LocalName {
    LocalName::parse(s).unwrap()
}

fn part(d: &CopyDir, text: &str) -> Part {
    let mut p = d.part().unwrap();
    p.file_mut().write_all(text.as_bytes()).unwrap();
    p
}

fn text(d: &CopyDir, n: &str) -> String {
    let mut s = String::new();
    d.read(&name(n)).unwrap().read_to_string(&mut s).unwrap();
    s
}

/// Range `v1` de côté, s'il existe, et met à sa place un lien vers `target`.
fn swap_folder(copy: &Path, target: &Path) {
    let v1 = copy.join("v1");
    let _ = fs::rename(&v1, copy.join("v9"));
    symlink(target, v1).unwrap();
}

/// Met un lien vers `target` à la place du fichier `path`.
fn swap_file(path: &Path, target: &Path) {
    let _ = fs::remove_file(path);
    symlink(target, path).unwrap();
}

#[track_caller]
fn assert_link<T>(r: Result<T, DirError>, at: &Path) {
    match r {
        Err(DirError::Link { path, outside }) => {
            assert_eq!(path, at);
            assert!(outside);
        }
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("lien suivi"),
    }
}

#[track_caller]
fn assert_occupied<T>(r: Result<T, DirError>, at: &Path, is_folder: bool) {
    match r {
        Err(DirError::Occupied { path, folder }) => {
            assert_eq!(path, at);
            assert_eq!(folder, is_folder);
        }
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("place prise non vue"),
    }
}

#[track_caller]
fn assert_absent<T>(r: Result<T, DirError>) {
    match r {
        Err(DirError::Io(e)) => assert_eq!(e.kind(), io::ErrorKind::NotFound),
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("fichier absent trouvé"),
    }
}

#[test]
fn the_kernel_confines_on_this_machine() {
    let tmp = tempfile::tempdir().unwrap();
    let d = CopyDir::open(tmp.path()).unwrap();
    assert_eq!(d.confinement(), Confinement::Kernel, "noyau 5.6 ou plus");
}

#[test]
fn a_part_is_committed_read_and_removed() {
    for how in BOTH {
        let at = Place::new(how);
        let d = at.open();
        for n in ["master.m3u8", "v1/seg-00001.ts", "origine/v1-index.m3u8"] {
            let p = part(&d, n);
            assert_eq!(p.path().parent(), Some(&*at.copy()));
            assert!(p.path().exists());
            d.commit(p, &name(n), false).unwrap();
            assert_eq!(text(&d, n), n);
        }
        d.commit_table(part(&d, "un"), false).unwrap();
        d.commit_table(part(&d, "deux"), true).unwrap();
        let mut table = String::new();
        d.read_table().unwrap().read_to_string(&mut table).unwrap();
        assert_eq!(table, "deux");

        assert_absent(d.read(&name("v1/absent.ts")));
        assert_absent(d.read(&name("a1/absent.ts")));
        assert_absent(d.remove(&name("v1/absent.ts")));
        d.remove(&name("v1/seg-00001.ts")).unwrap();
        assert_absent(d.read(&name("v1/seg-00001.ts")));
        assert_eq!(
            d.files(100).unwrap(),
            ["master.m3u8", "origine/v1-index.m3u8"]
        );
    }
}

#[test]
fn an_uncommitted_part_is_removed() {
    for how in BOTH {
        let at = Place::new(how);
        let d = at.open();
        drop(part(&d, "x"));
        assert_eq!(fs::read_dir(at.copy()).unwrap().count(), 0);

        // Le nom désigne désormais le fichier d'un autre : gardé.
        let p = part(&d, "x");
        let path = p.path().to_owned();
        fs::remove_file(&path).unwrap();
        fs::write(&path, "autre").unwrap();
        drop(p);
        assert_eq!(fs::read_to_string(&path).unwrap(), "autre");
    }
}

#[covers("COPY.SAFE.01")]
#[test]
fn link_planted_between_check_and_write() {
    for how in BOTH {
        for replace in [false, true] {
            // Posé avant `commit`, à la place du dossier.
            let at = Place::new(how);
            let before = at.state();
            let d = at.open();
            d.commit(part(&d, "a"), &name("v1/a.ts"), false).unwrap();
            let p = part(&d, "b");
            swap_folder(&at.copy(), &at.witness());
            assert_link(
                d.commit(p, &name("v1/x.ts"), replace),
                &at.copy().join("v1"),
            );
            assert_eq!(at.state(), before);

            // Posé dans `commit`, une fois le dossier jugé et ouvert : le fichier, posé
            // dans le vrai dossier, en est retiré.
            let at = Place::new(how);
            let before = at.state();
            let (copy, witness) = (at.copy(), at.witness());
            let d = at.open().hooked(move || swap_folder(&copy, &witness));
            let p = part(&d, "b");
            assert_link(
                d.commit(p, &name("v1/x.ts"), replace),
                &at.copy().join("v1"),
            );
            assert_eq!(at.state(), before);
            assert_eq!(fs::read_dir(at.copy().join("v9")).unwrap().count(), 0);

            // De même, le dossier remplacé par un autre dossier : le fichier n'est pas sous son nom.
            let at = Place::new(how);
            let v1 = at.copy().join("v1");
            let d = at.open().hooked(move || {
                fs::rename(&v1, v1.with_file_name("v9")).unwrap();
                fs::create_dir(&v1).unwrap();
            });
            let p = part(&d, "b");
            assert_absent(d.commit(p, &name("v1/x.ts"), replace));
            assert_eq!(fs::read_dir(at.copy().join("v9")).unwrap().count(), 0);

            // À la place du fichier final.
            let at = Place::new(how);
            let before = at.state();
            let d = at.open();
            let target = at.copy().join("x.ts");
            symlink(at.witness().join("x.ts"), &target).unwrap();
            assert_link(d.commit(part(&d, "b"), &name("x.ts"), replace), &target);
            assert!(target.is_symlink());
            assert_eq!(at.state(), before);
        }

        // Posé à la place du fichier final après le contrôle, où rien n'était : refusé, avec ou sans
        // `replace`.
        let at = Place::new(how);
        let before = at.state();
        let (target, outside) = (at.copy().join("x.ts"), at.witness().join("x.ts"));
        let hook = {
            let target = target.clone();
            move || swap_file(&target, &outside)
        };
        let d = at.open().hooked(hook);
        for replace in [false, true] {
            assert_link(d.commit(part(&d, "b"), &name("x.ts"), replace), &target);
            assert!(target.is_symlink());
            assert_eq!(at.state(), before);
            fs::remove_file(&target).unwrap();
        }
        // À la place d'un fichier à remplacer : le lien lui-même est remplacé, jamais suivi.
        fs::write(&target, "a").unwrap();
        d.commit(part(&d, "b"), &name("x.ts"), true).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "b");
        assert!(!target.is_symlink());
        assert_eq!(at.state(), before);
    }
}

/// Fichier remplacé par celui d'un autre programme aussitôt posé : la copie ne le dit pas fait.
#[covers("COPY.SAFE.01")]
#[test]
fn file_replaced_once_placed_is_not_ours() {
    for how in BOTH {
        let at = Place::new(how);
        let target = at.copy().join("x.ts");
        let mut d = at.open();
        d.placed_hook = Some({
            let target = target.clone();
            Box::new(move || {
                let other = target.with_file_name("autre");
                fs::write(&other, "autre").unwrap();
                fs::rename(&other, &target).unwrap();
            })
        });
        for replace in [false, true] {
            let _ = fs::remove_file(&target);
            let done = d.commit(part(&d, "a"), &name("x.ts"), replace);
            assert_occupied(done, &target, false);
            assert_eq!(fs::read_to_string(&target).unwrap(), "autre");
        }
    }
}

/// Système de fichiers sans `RENAME_NOREPLACE` où un lien dur a un autre numéro d'inœud (sshfs) : le
/// fichier est en place, et les suivants aussi.
#[test]
fn a_hard_link_with_another_inode_is_placed() {
    for how in BOTH {
        let at = Place::new(how);
        let target = at.copy().join("v1/x.ts");
        let mut d = at.open();
        d.naming = Naming::HardLink;
        d.linked_hook = Some({
            let target = target.clone();
            Box::new(move || {
                let other = target.with_file_name("autre");
                fs::copy(&target, &other).unwrap();
                fs::rename(&other, &target).unwrap();
            })
        });
        let p = part(&d, "a");
        let inode = p.file().metadata().unwrap().ino();
        d.commit(p, &name("v1/x.ts"), false).unwrap();
        assert_ne!(fs::metadata(&target).unwrap().ino(), inode);
        assert_eq!(text(&d, "v1/x.ts"), "a");
        assert_eq!(d.files(10).unwrap(), ["v1/x.ts"]);
        // Remplacé ensuite par un autre programme : vu, malgré l'inœud différent.
        d.placed_hook = Some({
            let target = target.clone();
            Box::new(move || {
                let other = target.with_file_name("autre");
                fs::write(&other, "autre").unwrap();
                fs::rename(&other, &target).unwrap();
            })
        });
        fs::remove_file(&target).unwrap();
        assert_occupied(
            d.commit(part(&d, "a"), &name("v1/x.ts"), false),
            &target,
            false,
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "autre");
    }
}

/// Un fichier à la place d'un sous-dossier est nommé et gardé (docs/05, m4 du lot 1).
#[ma_trace::covers("COPY.SAFE.01")]
#[test]
fn a_file_in_place_of_a_folder_is_named() {
    for how in BOTH {
        let at = Place::new(how);
        let v1 = at.copy().join("v1");
        fs::write(&v1, "autre").unwrap();
        let d = at.open();
        let done = d.commit(part(&d, "a"), &name("v1/x.ts"), true);
        assert_occupied(done, &v1, false);
        assert_eq!(fs::read_to_string(&v1).unwrap(), "autre");
    }
}

/// Le dossier remplacé par un autre où le même fichier porte le même nom : ce n'est pas le nôtre.
#[test]
fn the_same_file_in_another_folder_is_not_in_place() {
    for how in BOTH {
        let at = Place::new(how);
        let v1 = at.copy().join("v1");
        let mut d = at.open();
        d.placed_hook = Some({
            let v1 = v1.clone();
            Box::new(move || {
                let v9 = v1.with_file_name("v9");
                fs::rename(&v1, &v9).unwrap();
                fs::create_dir(&v1).unwrap();
                fs::hard_link(v9.join("x.ts"), v1.join("x.ts")).unwrap();
            })
        });
        let done = d.commit(part(&d, "a"), &name("v1/x.ts"), false);
        assert_occupied(done, &v1.join("x.ts"), false);
    }
}

/// Le fichier posé n'est retiré que si le nom mène ailleurs, pas sur une panne passagère.
#[test]
fn only_a_misplaced_file_is_removed() {
    let path = PathBuf::from("x.ts");
    let folder = false;
    for e in [
        DirError::Link {
            path: path.clone(),
            outside: true,
        },
        DirError::Occupied {
            path: path.clone(),
            folder,
        },
        DirError::Mount { path },
        Errno::NOENT.into(),
        Errno::XDEV.into(),
    ] {
        assert!(misplaced(&e), "{e:?}");
    }
    for e in [Errno::MFILE, Errno::NFILE, Errno::IO, Errno::ACCESS] {
        assert!(!misplaced(&e.into()), "{e:?}");
    }
}

/// Fichier posé, puis impossible à relire (ici, le dossier de la copie n'est plus traversable) : il est
/// dit posé, puisqu'il l'est. (Root le relit quand même.)
#[covers("COPY.SAFE.01")]
#[test]
fn a_placed_file_that_cannot_be_read_again_is_placed() {
    for how in BOTH {
        let at = Place::new(how);
        let mut d = at.open();
        d.commit(part(&d, "a"), &name("v1/w.ts"), false).unwrap();
        let mode = |copy: &Path, bits| {
            fs::set_permissions(copy, std::os::unix::fs::PermissionsExt::from_mode(bits)).unwrap();
        };
        let copy = at.copy();
        d.placed_hook = Some(Box::new(move || mode(&copy, 0o000)));
        let done = d.commit(part(&d, "b"), &name("v1/x.ts"), false);
        mode(&at.copy(), 0o755);
        assert!(done.is_ok(), "{done:?}");
        assert_eq!(text(&d, "v1/x.ts"), "b");
    }
}

/// Seuls les fichiers posés par la copie, verrou compris, sont retirés, s'ils sont encore les siens.
#[covers("COPY.SAFE.01")]
#[test]
fn discard_removes_only_what_was_placed() {
    let swap = |path: &Path| {
        let other = path.with_file_name("autre");
        fs::write(&other, "autre").unwrap();
        fs::rename(&other, path).unwrap();
    };
    for how in BOTH {
        let at = Place::new(how);
        let d = at.open();
        let lock = d.lock().unwrap();
        let made: Vec<Placed> = ["origine/a.mpd", "origine/b.mpd", "origine/c.mpd"]
            .map(|n| d.commit(part(&d, "a"), &name(n), false).unwrap())
            .into();
        swap(&at.copy().join("origine/b.mpd"));
        // Même inœud, autre contenu : comme un fichier qui aurait reçu l'inœud d'un fichier supprimé.
        fs::write(at.copy().join("origine/c.mpd"), "autre").unwrap();
        fs::write(at.copy().join(TABLE), "autre").unwrap();
        d.discard(&made);
        assert_eq!(d.files(10).unwrap(), ["origine/b.mpd", "origine/c.mpd"]);
        assert_eq!(text(&d, "origine/b.mpd"), "autre");
        assert_eq!(fs::read_to_string(at.copy().join(TABLE)).unwrap(), "autre");
        assert!(!at.copy().join(LOCK).exists());
        drop(lock);

        // Un verrou qui était déjà là n'est pas à elle.
        fs::write(at.copy().join(LOCK), "autre").unwrap();
        let d = at.open();
        let _lock = d.lock().unwrap();
        d.discard(&[]);
        assert_eq!(fs::read_to_string(at.copy().join(LOCK)).unwrap(), "autre");
        // Rien d'autre dedans : le dossier part aussi.
        let at = Place::new(how);
        let d = at.open();
        let _lock = d.lock().unwrap();
        d.discard(&[]);
        assert!(!at.copy().exists());
    }
}

/// Montage dans le dossier ouvert : `/proc` sous la racine du système, lue seulement.
#[covers("COPY.SAFE.01")]
#[test]
fn a_mount_is_refused_and_named() {
    let dev = |p: &str| fs::metadata(p).map(|m| m.dev()).ok();
    if !Path::new("/proc/version").is_file() || dev("/proc") == dev("/") {
        eprintln!("aucun montage /proc ici : essai sauté");
        return;
    }
    for how in BOTH {
        let d = CopyDir::open(Path::new("/")).unwrap().with(how);
        match d.read(&name("proc/version")) {
            Err(DirError::Mount { path }) => assert_eq!(path, Path::new("/proc")),
            Err(e) => panic!("{e:?}"),
            Ok(_) => panic!("montage traversé"),
        }
    }
}

/// Une liste dit un montage par son nom et passe un dossier disparu, sans échouer.
#[test]
fn a_list_survives_a_mount_and_a_vanished_folder() {
    let dev = |p: &str| fs::metadata(p).map(|m| m.dev()).ok();
    for how in BOTH {
        let d = CopyDir::open(Path::new("/")).unwrap().with(how);
        let mut found = Vec::new();
        d.visit_folder("v7-disparu".to_owned(), &mut |n| {
            found.push(n);
            true
        })
        .unwrap();
        assert_eq!(found, [] as [String; 0]);
        if dev("/proc").is_some() && dev("/proc") != dev("/") {
            d.visit_folder("proc".to_owned(), &mut |n| {
                found.push(n);
                true
            })
            .unwrap();
            assert_eq!(found, ["proc"]);
        }
    }
}

#[covers("COPY.SAFE.01")]
#[test]
fn link_planted_before_a_read_or_a_removal() {
    for how in BOTH {
        // À la place du dossier.
        let at = Place::new(how);
        let before = at.state();
        let d = at.open();
        d.commit(part(&d, "a"), &name("v1/x.ts"), false).unwrap();
        swap_folder(&at.copy(), &at.witness());
        let v1 = at.copy().join("v1");
        assert_link(d.read(&name("v1/x.ts")), &v1);
        assert_link(d.remove(&name("v1/x.ts")), &v1);
        assert_eq!(at.state(), before);

        // Une fois le dossier ouvert : l'opération vaut pour le vrai dossier.
        fs::remove_file(&v1).unwrap();
        fs::rename(at.copy().join("v9"), &v1).unwrap();
        let (copy, witness) = (at.copy(), at.witness());
        let d = at.open().hooked(move || swap_folder(&copy, &witness));
        assert_eq!(text(&d, "v1/x.ts"), "a");
        fs::remove_file(&v1).unwrap();
        fs::rename(at.copy().join("v9"), &v1).unwrap();
        d.remove(&name("v1/x.ts")).unwrap();
        assert!(!at.copy().join("v9/x.ts").exists());
        assert_eq!(at.state(), before);

        // À la place du fichier, avant et après le contrôle.
        let at = Place::new(how);
        let before = at.state();
        let (target, outside) = (at.copy().join("x.ts"), at.witness().join("x.ts"));
        swap_file(&target, &outside);
        let d = at.open();
        assert_link(d.read(&name("x.ts")), &target);
        assert_link(d.remove(&name("x.ts")), &target);
        let hook = {
            let target = target.clone();
            move || swap_file(&target, &outside)
        };
        let d = at.open().hooked(hook);
        fs::remove_file(&target).unwrap();
        fs::write(&target, "a").unwrap();
        assert_link(d.read(&name("x.ts")), &target);
        fs::remove_file(&target).unwrap();
        fs::write(&target, "a").unwrap();
        // Seul le lien posé entre-temps est retiré.
        d.remove(&name("x.ts")).unwrap();
        assert!(!target.is_symlink());
        assert_eq!(at.state(), before);
    }
}

#[covers("COPY.SAFE.01")]
#[test]
fn link_planted_around_a_part() {
    for how in BOTH {
        // La copie elle-même remplacée par un lien : le dossier ouvert reste le bon.
        let at = Place::new(how);
        let before = at.state();
        let d = at.open();
        let aside = at.tmp.path().join("ailleurs");
        fs::rename(at.copy(), &aside).unwrap();
        symlink(at.witness(), at.copy()).unwrap();
        d.commit(part(&d, "a"), &name("v1/x.ts"), false).unwrap();
        d.lock().unwrap().unwrap();
        assert_eq!(fs::read_to_string(aside.join("v1/x.ts")).unwrap(), "a");
        assert_eq!(at.state(), before);
        assert_link(CopyDir::open(&at.copy()), &at.copy());
        // Un « / » final ferait suivre le lien par le noyau.
        assert_link(CopyDir::open(&at.copy().join("")), &at.copy());

        // Le fichier partiel remplacé par un lien : ni placé, ni suivi, ni supprimé.
        let at = Place::new(how);
        let before = at.state();
        let d = at.open();
        let p = part(&d, "a");
        let path = p.path().to_owned();
        swap_file(&path, &at.witness().join("x.ts"));
        assert_link(d.commit(p, &name("x.ts"), true), &path);
        assert!(path.is_symlink());
        assert!(!at.copy().join("x.ts").exists());

        // Verrou et table.
        for n in [LOCK, TABLE] {
            symlink(at.witness().join("x.ts"), at.copy().join(n)).unwrap();
        }
        assert_link(d.lock(), &at.copy().join(LOCK));
        assert_link(d.read_table(), &at.copy().join(TABLE));
        assert_link(d.commit_table(part(&d, "a"), true), &at.copy().join(TABLE));
        assert_eq!(at.state(), before);
    }
}

#[test]
fn a_link_inside_the_copy_is_refused_and_not_said_outside() {
    for how in BOTH {
        let at = Place::new(how);
        let d = at.open();
        d.commit(part(&d, "a"), &name("a1/x.ts"), false).unwrap();
        symlink("a1", at.copy().join("v1")).unwrap();
        symlink("nulle-part", at.copy().join("y.ts")).unwrap();
        for n in ["v1/x.ts", "y.ts"] {
            assert!(matches!(
                d.read(&name(n)),
                Err(DirError::Link { outside: false, .. })
            ));
        }
    }
}

/// Lève son drapeau à sa destruction.
struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[covers("COPY.SAFE.01")]
#[test]
fn racing_links_never_escape() {
    const ROUNDS: u32 = 2_000;
    for how in BOTH {
        let at = Place::new(how);
        fs::remove_file(at.witness().join("x.ts")).unwrap();
        let d = at.open();
        let (v1, link) = (at.copy().join("v1"), at.tmp.path().join("lien"));
        fs::create_dir(&v1).unwrap();
        symlink(at.witness(), &link).unwrap();
        let before = at.state();
        let (swaps, done) = (AtomicU32::new(0), AtomicBool::new(false));
        std::thread::scope(|s| {
            s.spawn(|| {
                while swaps.load(Ordering::Relaxed) < ROUNDS || !done.load(Ordering::Relaxed) {
                    let cwd = rustix::fs::CWD;
                    renameat_with(cwd, &v1, cwd, &link, RenameFlags::EXCHANGE).unwrap();
                    swaps.fetch_add(1, Ordering::Relaxed);
                }
            });
            // Même si une vérification échoue, l'autre fil s'arrête.
            let _stop = Stop(&done);
            let (mut placed, mut refused) = (0, 0);
            for i in 0..ROUNDS {
                let n = name(&format!("v1/seg-{i:05}.ts"));
                match d.commit(part(&d, "a"), &n, i % 2 == 0) {
                    Ok(_) => placed += 1,
                    Err(DirError::Link { .. } | DirError::Io(_)) => refused += 1,
                    Err(e) => panic!("{e:?}"),
                }
                // Refusé ou fait dans le vrai dossier, selon l'instant.
                let _ = d.read(&n);
                let _ = d.remove(&n);
            }
            assert!(
                placed > 0 && refused > 0,
                "{placed} placés, {refused} refusés"
            );
        });
        assert_eq!(at.state(), before);
    }
}

#[covers("COPY.SAFE.01")]
#[test]
fn unlisted_file_survives_commit() {
    for how in BOTH {
        for naming in [Naming::Exclusive, Naming::HardLink, Naming::Checked] {
            let at = Place::new(how);
            let mut d = at.open();
            d.naming = naming;
            let target = at.copy().join("v1/x.ts");
            fs::create_dir(at.copy().join("v1")).unwrap();
            fs::write(&target, "à l'utilisateur").unwrap();
            assert_occupied(
                d.commit(part(&d, "a"), &name("v1/x.ts"), false),
                &target,
                false,
            );
            assert_eq!(text(&d, "v1/x.ts"), "à l'utilisateur");
            d.commit(part(&d, "a"), &name("v1/x.ts"), true).unwrap();
            assert_eq!(text(&d, "v1/x.ts"), "a");
            d.commit(part(&d, "b"), &name("v1/y.ts"), false).unwrap();
            assert_eq!(text(&d, "v1/y.ts"), "b");
            // Aucun fichier partiel laissé.
            assert_eq!(fs::read_dir(at.copy()).unwrap().count(), 1);

            // Un dossier n'est jamais remplacé, ni un fichier pris pour un dossier.
            fs::create_dir(at.copy().join("z.ts")).unwrap();
            fs::write(at.copy().join("a1"), "").unwrap();
            for replace in [false, true] {
                assert_occupied(
                    d.commit(part(&d, "a"), &name("z.ts"), replace),
                    &at.copy().join("z.ts"),
                    true,
                );
                assert_occupied(
                    d.commit(part(&d, "a"), &name("a1/x.ts"), replace),
                    &at.copy().join("a1"),
                    false,
                );
            }
        }
    }
}

/// Fichier créé par un autre programme entre le contrôle et le renommage.
#[covers("COPY.SAFE.01")]
#[test]
fn file_created_after_the_check_survives_commit() {
    for how in BOTH {
        for naming in [Naming::Exclusive, Naming::HardLink, Naming::Checked] {
            let at = Place::new(how);
            let target = at.copy().join("x.ts");
            let hook = {
                let target = target.clone();
                move || fs::write(&target, "autre").unwrap()
            };
            let mut d = at.open().hooked(hook);
            d.naming = naming;
            for replace in [false, true] {
                let done = d.commit(part(&d, "a"), &name("x.ts"), replace);
                assert_occupied(done, &target, false);
                assert_eq!(fs::read_to_string(&target).unwrap(), "autre");
                fs::remove_file(&target).unwrap();
            }
        }
    }
}

const CHILD_COPY: &str = "MA_TEST_COPY_LOCK";

/// Processus lancé par [`two_locks_conflict`] : dit si la copie est tenue ailleurs ; seul, ne fait
/// rien.
#[test]
#[ignore = "processus fils d'un autre test"]
fn child_tries_the_lock() {
    let Some(copy) = std::env::var_os(CHILD_COPY) else {
        return;
    };
    let said = match CopyDir::open(Path::new(&copy)).unwrap().lock() {
        Ok(Some(_)) => "LIBRE",
        Err(DirError::Busy { .. }) => "TENUE",
        other => panic!("{other:?}"),
    };
    println!("{said}");
}

fn asked_by_another_process(copy: &Path) -> String {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["ott::copy::dir::tests::child_tries_the_lock"])
        .args(["--ignored", "--exact", "--nocapture"])
        .env(CHILD_COPY, copy)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[covers("COPY.SAFE.01")]
#[test]
fn two_locks_conflict() {
    for how in BOTH {
        let at = Place::new(how);
        let (one, two) = (at.open(), at.open());
        let held = one.lock().unwrap().expect("verrou");
        assert!(matches!(two.lock(), Err(DirError::Busy { path }) if path == at.copy()));
        assert!(asked_by_another_process(&at.copy()).contains("TENUE"));
        drop(held);
        assert!(at.copy().join(LOCK).is_file(), "gardé après usage");
        assert!(asked_by_another_process(&at.copy()).contains("LIBRE"));
        assert!(two.lock().unwrap().is_some());
    }
}

#[test]
fn name_taken_gets_a_number() {
    let tmp = tempfile::tempdir().unwrap();
    let dest = tmp.path();
    let wanted = CopyName::parse("exemple.invalid-2026-12-30").unwrap();
    let base = dest.join(wanted.as_str());
    let created = |expected: &str| {
        let (d, got) = CopyDir::create(dest, &wanted).unwrap();
        assert_eq!(got.as_str(), expected);
        assert_eq!(d.shown(), dest.join(expected));
        d.commit(part(&d, "a"), &name("v1/x.ts"), false).unwrap();
        assert!(dest.join(expected).join("v1/x.ts").is_file());
    };
    created("exemple.invalid-2026-12-30");
    created("exemple.invalid-2026-12-30-2");
    created("exemple.invalid-2026-12-30-3");

    // Un fichier, puis un lien sans cible, à la place.
    fs::remove_dir_all(&base).unwrap();
    fs::write(&base, "à l'utilisateur").unwrap();
    created("exemple.invalid-2026-12-30-4");
    fs::remove_file(&base).unwrap();
    symlink(dest.join("nulle-part"), &base).unwrap();
    created("exemple.invalid-2026-12-30-5");
    assert!(base.is_symlink());
    assert!(!dest.join("nulle-part").exists());

    assert_absent(CopyDir::create(&dest.join("absent"), &wanted));
}

/// La première table ne remplace pas un fichier apparu depuis le contrôle.
#[covers("COPY.SAFE.01")]
#[test]
fn first_table_never_overwrites() {
    for how in BOTH {
        let at = Place::new(how);
        let table = at.copy().join(TABLE);
        let hook = {
            let table = table.clone();
            move || fs::write(&table, "autre").unwrap()
        };
        let d = at.open().hooked(hook);
        for replace in [true, false] {
            let _ = fs::remove_file(&table);
            assert_occupied(d.commit_table(part(&d, "a"), replace), &table, false);
            assert_eq!(fs::read_to_string(&table).unwrap(), "autre");
        }
        // Déjà là au contrôle : seule une copie qui a sa table la remplace.
        let d = at.open();
        assert_occupied(d.commit_table(part(&d, "a"), false), &table, false);
        assert_eq!(fs::read_to_string(&table).unwrap(), "autre");
    }
}

/// Dossier remplacé juste après sa création par celui d'un autre, qui n'est pas vide.
#[covers("COPY.SAFE.01")]
#[test]
fn a_new_folder_must_be_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let wanted = CopyName::parse("exemple.invalid-2026-12-30").unwrap();
    let base = tmp.path().join(wanted.as_str());
    let r = CopyDir::create_then(tmp.path(), &wanted, |made| {
        fs::write(made.join("autre"), "").unwrap();
    });
    assert_occupied(r, &base, true);
    assert!(base.join("autre").is_file());
}

/// Dossier créé mais impossible à ouvrir : rien n'est laissé. (Root l'ouvre quand même.)
#[test]
fn an_unusable_new_folder_is_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let wanted = CopyName::parse("exemple.invalid-2026-12-30").unwrap();
    let closed = |made: &Path| {
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o000);
        fs::set_permissions(made, mode).unwrap();
    };
    if let Err(e) = CopyDir::create_then(tmp.path(), &wanted, closed) {
        assert!(matches!(e, DirError::Io(_)), "{e:?}");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }
}

#[test]
fn fifo_is_never_opened_blocking() {
    // Dans un fil : une ouverture bloquante ferait échouer le test au lieu de le figer.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mkfifo = |p: &Path| {
            let mode = Mode::from_raw_mode(0o600);
            rustix::fs::mknodat(rustix::fs::CWD, p, FileType::Fifo, mode, 0).unwrap();
        };
        for how in BOTH {
            let at = Place::new(how);
            let d = at.open();
            for n in ["x.ts", LOCK, TABLE] {
                mkfifo(&at.copy().join(n));
            }
            let x = at.copy().join("x.ts");
            assert_occupied(d.read(&name("x.ts")), &x, false);
            assert_occupied(d.remove(&name("x.ts")), &x, false);
            assert_occupied(d.commit(part(&d, "a"), &name("x.ts"), true), &x, false);
            assert_occupied(d.lock(), &at.copy().join(LOCK), false);
            assert_occupied(d.read_table(), &at.copy().join(TABLE), false);

            // Posé après le contrôle : ouvert sans bloquer, puis refusé.
            let y = at.copy().join("y.ts");
            fs::write(&y, "a").unwrap();
            let hook = {
                let y = y.clone();
                move || {
                    fs::remove_file(&y).unwrap();
                    mkfifo(&y);
                }
            };
            assert_occupied(at.open().hooked(hook).read(&name("y.ts")), &y, false);
        }
        tx.send(()).unwrap();
    });
    rx.recv_timeout(std::time::Duration::from_secs(20))
        .expect("ouverture bloquée ou essai en échec");
}

#[test]
fn files_lists_links_and_unknown_folders() {
    for how in BOTH {
        let at = Place::new(how);
        let d = at.open();
        for n in ["master.m3u8", "v1/x.ts", "v1/y.ts", "origine/master.m3u8"] {
            d.commit(part(&d, n), &name(n), false).unwrap();
        }
        d.commit_table(part(&d, ""), false).unwrap();
        let _lock = d.lock().unwrap();
        let _part = part(&d, "");
        fs::create_dir_all(at.copy().join("Photos/été")).unwrap();
        fs::create_dir(at.copy().join("v1/dedans")).unwrap();
        fs::write(at.copy().join("Note à moi.txt"), "").unwrap();
        symlink(at.witness(), at.copy().join("a1")).unwrap();
        symlink(at.witness().join("x.ts"), at.copy().join("v1/z.ts")).unwrap();
        let all = [
            "Note à moi.txt",
            "Photos",
            "a1",
            "master.m3u8",
            "origine/master.m3u8",
            "v1/dedans",
            "v1/x.ts",
            "v1/y.ts",
            "v1/z.ts",
        ];
        assert_eq!(d.files(100).unwrap(), all);
        for max in [0, 1, 4, 6, 9] {
            assert_eq!(d.files(max).unwrap().len(), max);
        }
    }
}
