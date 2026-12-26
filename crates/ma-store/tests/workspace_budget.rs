//! Espace de travail borné : cache de segments, taille occupée (journal compris), vidage.
#![allow(
    clippy::assert_is_empty,
    clippy::case_sensitive_file_extension_comparisons
)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_store::{StoreError, StoreOptions, Workspace};

const MIB: u64 = 1024 * 1024;

/// Dossier temporaire en 0700 (voir `tests/workspace.rs`), supprimé à la destruction.
fn private_tempdir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
    d
}

fn open(dir: &Path) -> Arc<Workspace> {
    Arc::new(Workspace::open(dir).unwrap().0)
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// Octets de motif reconnaissable : `i` vaut `(i + seed) % 251`.
fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| u8::try_from((i + usize::from(seed)) % 251).unwrap())
        .collect()
}

fn mib(n: f64) -> usize {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let v = (n * MIB as f64) as usize;
    v
}

/// Instance morte simulée : verrou libre (personne ne le tient), une base et un cache.
fn dead_instance(dir: &Path, inst: &str) {
    fs::write(dir.join(format!("{inst}.lock")), b"").unwrap();
    fs::write(dir.join(format!("{inst}-0.sqlite")), vec![0u8; 8192]).unwrap();
    fs::write(dir.join(format!("{inst}-0.sqlite-wal")), vec![0u8; 4096]).unwrap();
    let segs = dir.join(format!("{inst}-1.segs"));
    fs::create_dir(&segs).unwrap();
    fs::write(segs.join("7.seg"), vec![1u8; 1000]).unwrap();
}

fn file_len(p: &Path) -> u64 {
    fs::symlink_metadata(p).map_or(0, |m| m.len())
}

fn with_suffix(p: &Path, s: &str) -> std::path::PathBuf {
    let mut o = p.as_os_str().to_owned();
    o.push(s);
    o.into()
}

#[ma_trace::covers("SEG.TABLE.04")]
#[test]
fn seg_cache_roundtrip() {
    let d = private_tempdir();
    let ws = open(d.path());
    let cache = ws.create_seg_cache().unwrap();
    let seg = pattern(4000, 3);
    cache.put(3, &seg).unwrap();
    assert!(cache.contains(3));
    assert_eq!(cache.bytes(), 4000);
    let mut buf = [0u8; 16];
    assert_eq!(cache.read_at(3, 10, &mut buf).unwrap(), Some(16));
    assert_eq!(&buf[..], &seg[10..26]);
    // Lecture qui déborde la fin du segment : seulement ce qui reste.
    assert_eq!(cache.read_at(3, 3990, &mut buf).unwrap(), Some(10));
    assert_eq!(&buf[..10], &seg[3990..]);
    assert_eq!(cache.read_at(3, 4000, &mut buf).unwrap(), Some(0));
    assert_eq!(cache.read_at(4, 0, &mut buf).unwrap(), None);
    assert!(!cache.contains(4));
}

/// Écriture interrompue ([`SegCache::put_while`]) : vue avant chaque Mio, rien n'est gardé.
#[ma_trace::covers("SEG.TABLE.04")]
#[test]
fn seg_cache_put_can_be_interrupted() {
    let d = private_tempdir();
    let ws = open(d.path());
    let cache = ws.create_seg_cache().unwrap();
    let asked = std::cell::Cell::new(0u32);
    let e = cache
        .put_while(1, &pattern(mib(8.0), 1), &|| {
            asked.set(asked.get() + 1);
            asked.get() <= 2
        })
        .unwrap_err();
    assert!(
        matches!(&e, StoreError::Io(e) if e.kind() == std::io::ErrorKind::Interrupted),
        "{e:?}"
    );
    assert_eq!(asked.get(), 3, "arrêt au 3e morceau, pas à la fin");
    assert!(!cache.contains(1));
    assert_eq!(cache.bytes(), 0);
    assert_eq!(std::fs::read_dir(cache.dir()).unwrap().count(), 0);
}

#[ma_trace::covers("SEG.TABLE.04")]
#[ma_trace::covers("WORK.MAX.01")]
#[test]
fn seg_cache_evicts_lru_under_budget() {
    let d = private_tempdir();
    let ws = open(d.path());
    ws.set_max_bytes(Some(3 * MIB));
    let cache = ws.create_seg_cache().unwrap();
    let mut buf = [0u8; 8];
    cache.put(1, &pattern(mib(1.5), 1)).unwrap();
    cache.put(2, &pattern(mib(1.5), 2)).unwrap();
    assert!(cache.contains(1) && cache.contains(2));
    // 2 est lu en dernier : à l'arrivée de 3, le moins récent (1) est libéré.
    assert_eq!(cache.read_at(2, 0, &mut buf).unwrap(), Some(8));
    cache.put(3, &pattern(mib(1.5), 3)).unwrap();
    assert!(
        !cache.contains(1),
        "le moins récemment lu est libéré en premier"
    );
    assert!(cache.contains(2) && cache.contains(3));
    assert_eq!(cache.read_at(1, 0, &mut buf).unwrap(), None);
    assert!(cache.bytes() <= 3 * MIB);
    // La lecture, pas l'insertion, fait l'ordre : 2 relu, 3 devient le moins récent.
    assert_eq!(cache.read_at(2, 0, &mut buf).unwrap(), Some(8));
    cache.put(4, &pattern(mib(1.5), 4)).unwrap();
    assert!(!cache.contains(3) && cache.contains(2) && cache.contains(4));
    assert_eq!(buf, pattern(8, 2)[..]);
}

#[ma_trace::covers("SEG.TABLE.04")]
#[test]
fn seg_cache_removed_on_drop() {
    let d = private_tempdir();
    let ws = open(d.path());
    let cache = ws.create_seg_cache().unwrap();
    cache.put(1, &pattern(100, 1)).unwrap();
    let segs: Vec<String> = names(d.path())
        .into_iter()
        .filter(|n| n.ends_with(".segs"))
        .collect();
    assert_eq!(segs.len(), 1, "{:?}", names(d.path()));
    assert!(segs[0].starts_with(&format!("{}-", ws.instance())));
    drop(cache);
    assert_eq!(names(d.path()), vec![format!("{}.lock", ws.instance())]);
}

#[ma_trace::covers("SEG.TABLE.04")]
#[ma_trace::covers("WORK.EMPTY.01")]
#[test]
fn startup_cleanup_removes_dead_seg_dirs() {
    let d = private_tempdir();
    // Instance vivante : un espace ouvert dans le même dossier, avec son cache.
    let live = open(d.path());
    let live_cache = live.create_seg_cache().unwrap();
    live_cache.put(1, &pattern(10, 1)).unwrap();
    dead_instance(d.path(), "ma-999999999-abcdef");
    let (me, report) = Workspace::open(d.path()).unwrap();
    let left = names(d.path());
    assert!(
        !left.iter().any(|n| n.starts_with("ma-999999999-abcdef")),
        "{left:?}"
    );
    assert!(
        report
            .removed
            .iter()
            .any(|p| p.to_string_lossy().ends_with("ma-999999999-abcdef-1.segs")),
        "{:?}",
        report.removed
    );
    assert!(live_cache.contains(1));
    let mut buf = [0u8; 4];
    assert_eq!(live_cache.read_at(1, 0, &mut buf).unwrap(), Some(4));
    assert!(
        left.iter()
            .any(|n| n.starts_with(live.instance()) && n.ends_with(".segs"))
    );
    drop(me);
}

#[ma_trace::covers("WORK.EMPTY.01")]
#[test]
fn empty_refused_while_store_open() {
    let d = private_tempdir();
    let ws = open(d.path());
    let store = ws.create_store(StoreOptions::default()).unwrap();
    assert!(matches!(ws.empty(), Err(StoreError::Busy)));
    assert!(store.path().exists());
    // Un cache ouvert refuse aussi le vidage : ses fichiers sont en service.
    drop(store);
    let cache = ws.create_seg_cache().unwrap();
    assert!(matches!(ws.empty(), Err(StoreError::Busy)));
    drop(cache);
    ws.empty().unwrap();
}

#[ma_trace::covers("WORK.EMPTY.01")]
#[test]
fn empty_removes_all_dead_files() {
    let d = private_tempdir();
    let ws = open(d.path());
    // Laissés après l'ouverture : le nettoyage du démarrage ne les a pas vus.
    dead_instance(d.path(), "ma-999999998-abcdef");
    // Reste de l'instance elle-même (base dont la suppression aurait échoué).
    fs::write(
        d.path().join(format!("{}-9.sqlite", ws.instance())),
        [0u8; 512],
    )
    .unwrap();
    // Instance vivante : son verrou et ses fichiers restent.
    let live = open(d.path());
    let live_store = live.create_store(StoreOptions::default()).unwrap();
    // Fichier étranger : jamais touché.
    fs::write(d.path().join("notes.txt"), b"x").unwrap();
    assert!(ws.usage().unwrap().used_bytes > 0);
    let report = ws.empty().unwrap();
    assert!(!report.removed.is_empty());
    let left = names(d.path());
    assert!(
        !left.iter().any(|n| n.starts_with("ma-999999998-")),
        "{left:?}"
    );
    assert!(
        !left.contains(&format!("{}-9.sqlite", ws.instance())),
        "{left:?}"
    );
    assert!(left.contains(&format!("{}.lock", ws.instance())));
    assert!(left.contains(&format!("{}.lock", live.instance())));
    assert!(live_store.path().exists());
    assert!(left.contains(&"notes.txt".to_owned()));
    drop(live_store);
    drop(live);
    // Plus rien que le verrou de l'instance (vide) et le fichier étranger.
    assert_eq!(ws.usage().unwrap().used_bytes, 0);
}

#[ma_trace::covers("WORK.MAX.01")]
#[test]
fn over_budget_when_base_alone_exceeds() {
    let d = private_tempdir();
    let ws = open(d.path());
    assert_eq!(ws.max_bytes(), Some(ma_store::DEFAULT_MAX_BYTES));
    assert!(!ws.over_budget());
    let store = ws.create_store(StoreOptions::default()).unwrap();
    store.put_frames(1, 0, 64, vec![7; 64 * 2000]).unwrap();
    store.flush().unwrap();
    let base = file_len(store.path())
        + file_len(&with_suffix(store.path(), "-wal"))
        + file_len(&with_suffix(store.path(), "-shm"));
    assert!(base > 0);
    // Base et cache au-delà de la borne, base seule en deçà : le cache cède, pas de dépassement.
    let cache = ws.create_seg_cache().unwrap();
    ws.set_max_bytes(Some(base + 3 * MIB));
    cache.put(1, &pattern(mib(2.0), 1)).unwrap();
    ws.set_max_bytes(Some(base + MIB));
    assert!(!ws.over_budget());
    assert_eq!(cache.bytes(), 0, "le cache est vidé avant de conclure");
    // Base seule au-delà : dépassement.
    ws.set_max_bytes(Some(base / 2));
    assert!(ws.over_budget());
    ws.set_max_bytes(None);
    assert!(!ws.over_budget());
    drop(store);
}

#[ma_trace::covers("WORK.MAX.01")]
#[test]
fn usage_counts_wal() {
    let d = private_tempdir();
    let ws = open(d.path());
    ws.set_max_bytes(Some(5 * MIB));
    let store = ws.create_store(StoreOptions::default()).unwrap();
    store.put_frames(1, 0, 64, vec![7; 64 * 500]).unwrap();
    store.flush().unwrap();
    let wal = file_len(&with_suffix(store.path(), "-wal"));
    assert!(wal > 0, "le -wal n'est pas vide");
    let files = file_len(store.path()) + wal + file_len(&with_suffix(store.path(), "-shm"));
    let u = ws.usage().unwrap();
    assert_eq!(u.used_bytes, files);
    assert_eq!(u.max_bytes, Some(5 * MIB));
    assert!(u.free_disk_bytes.is_some_and(|f| f > 0));
    // Le cache compte aussi.
    let cache = ws.create_seg_cache().unwrap();
    cache.put(1, &pattern(1000, 1)).unwrap();
    assert_eq!(ws.usage().unwrap().used_bytes, files + 1000);
}

#[ma_trace::covers("WORK.MAX.01")]
#[test]
fn wal_truncated_after_index() {
    let d = private_tempdir();
    let ws = open(d.path());
    let store = ws.create_store(StoreOptions::default()).unwrap();
    for b in 0..20u32 {
        store
            .put_frames(1, b * 1000, 64, vec![u8::try_from(b).unwrap(); 64 * 1000])
            .unwrap();
    }
    store.flush().unwrap();
    let wal = with_suffix(store.path(), "-wal");
    assert!(file_len(&wal) > 64 * 1024, "{}", file_len(&wal));
    store.index_done().unwrap();
    store.flush().unwrap();
    assert!(file_len(&wal) <= 4096, "{}", file_len(&wal));
    assert_eq!(store.writer_stats().wal_truncations, 1);
    // Le contenu reste lisible.
    assert_eq!(store.frame_row(1, 19_999).unwrap(), Some(vec![19; 64]));
}

#[ma_trace::covers("WORK.EMPTY.01")]
#[test]
fn cleanup_never_follows_symlink() {
    let d = private_tempdir();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("1.seg"), b"precious").unwrap();
    // Instance morte : verrou libre, et un « cache » qui est un lien vers un dossier extérieur.
    fs::write(d.path().join("ma-999999997-abcdef.lock"), b"").unwrap();
    let link = d.path().join("ma-999999997-abcdef-1.segs");
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    let (ws, _) = Workspace::open(d.path()).unwrap();
    assert!(fs::symlink_metadata(&link).is_err(), "le lien est retiré");
    assert_eq!(
        fs::read(outside.path().join("1.seg")).unwrap(),
        b"precious".to_vec()
    );
    // Même règle pour le vidage.
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    ws.empty().unwrap();
    assert!(fs::symlink_metadata(&link).is_err());
    assert!(outside.path().join("1.seg").exists());
}

#[ma_trace::covers("WORK.MAX.01")]
#[ma_trace::covers("SEG.TABLE.04")]
#[test]
fn seg_cache_put_larger_than_budget() {
    let d = private_tempdir();
    let ws = open(d.path());
    ws.set_max_bytes(Some(MIB));
    let cache = ws.create_seg_cache().unwrap();
    cache.put(1, &pattern(1000, 1)).unwrap();
    assert!(matches!(
        cache.put(2, &pattern(mib(2.0), 2)),
        Err(StoreError::WorkspaceFull)
    ));
    assert!(!cache.contains(2));
    assert!(
        cache.contains(1),
        "rien n'est libéré pour un segment qui ne tiendra pas"
    );
    assert_eq!(cache.bytes(), 1000);
    assert_eq!(ws.usage().unwrap().used_bytes, 1000, "rien n'est écrit");
}

#[ma_trace::covers("WORK.MAX.01")]
#[test]
fn wal_truncation_deferred_while_reader_holds_snapshot() {
    let d = private_tempdir();
    let ws = open(d.path());
    let store = ws.create_store(StoreOptions::default()).unwrap();
    store.put_frames(1, 0, 64, vec![1; 64 * 1000]).unwrap();
    store.flush().unwrap();
    // Lecteur qui tient un instantané : la troncature ne peut pas se faire.
    let reader = rusqlite::Connection::open(store.path()).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let n: i64 = reader
        .query_row("SELECT count(*) FROM frames", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1000);
    store.put_frames(1, 1000, 64, vec![2; 64 * 1000]).unwrap();
    let t = Instant::now();
    store.index_done().unwrap();
    store.flush().unwrap();
    assert!(
        t.elapsed() < Duration::from_secs(1),
        "l'écrivain n'attend pas le lecteur"
    );
    let stats = store.writer_stats();
    assert_eq!(stats.wal_truncations, 0);
    assert!(stats.wal_truncations_deferred >= 1);
    let wal = with_suffix(store.path(), "-wal");
    assert!(file_len(&wal) > 4096);
    // L'écriture continue normalement.
    store.put_frames(1, 2000, 64, vec![3; 64 * 10]).unwrap();
    store.flush().unwrap();
    // Le lecteur lâche son instantané : un essai suivant, écrivain inoccupé, tronque.
    reader.execute_batch("COMMIT").unwrap();
    drop(reader);
    let deadline = Instant::now() + Duration::from_secs(10);
    while store.writer_stats().wal_truncations == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(store.writer_stats().wal_truncations, 1);
    assert!(file_len(&wal) <= 4096, "{}", file_len(&wal));
    assert_eq!(store.frame_row(1, 2009).unwrap(), Some(vec![3; 64]));
}

#[ma_trace::covers("WORK.MAX.01")]
#[test]
fn low_disk_is_reported_without_failing() {
    let d = private_tempdir();
    let ws = open(d.path());
    let free = ws.usage().unwrap().free_disk_bytes.unwrap();
    ws.set_max_bytes(Some(free.saturating_add(1024 * MIB)));
    let m = ws.low_disk().expect("borne au-delà de la place libre");
    assert_eq!(m.id, "store-workspace-low-disk");
    ws.set_max_bytes(Some(1));
    assert!(ws.low_disk().is_none());
    ws.set_max_bytes(None);
    assert!(ws.low_disk().is_none());
    assert_eq!(ws.usage().unwrap().max_bytes, None);
}

/// Revue de la Tâche 5 (I1) : un lecteur qui a trouvé le segment, puis le voit libéré et remis
/// en cache pendant qu'il ouvre le fichier, ne lit jamais un fichier en cours d'écriture.
#[ma_trace::covers("SEG.TABLE.04")]
#[test]
fn reader_never_sees_a_partial_segment() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    let d = private_tempdir();
    let ws = open(d.path());
    let cache = ws.create_seg_cache().unwrap();
    let seg = pattern(mib(1.0), 5);
    cache.put(1, &seg).unwrap();
    let (half_tx, half_rx) = mpsc::channel::<()>();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let go_rx = std::sync::Mutex::new(go_rx);
    // Écriture retenue à mi-fichier jusqu'au signal.
    cache.set_write_hook(Some(Box::new(move || {
        let _ = half_tx.send(());
        let _ = go_rx.lock().unwrap().recv_timeout(Duration::from_secs(10));
    })));
    let writer = std::sync::Mutex::new(None);
    let fired = AtomicBool::new(false);
    std::thread::scope(|s| {
        let (ws2, c2) = (Arc::clone(&ws), Arc::clone(&cache));
        let seg2 = seg.clone();
        let (writer, fired) = (&writer, &fired);
        let hook = move || {
            if fired.swap(true, Ordering::SeqCst) {
                return;
            }
            // Le segment est libéré (borne minuscule), puis remis en cache par un autre fil,
            // retenu à mi-écriture.
            ws2.set_max_bytes(Some(1));
            ws2.over_budget();
            ws2.set_max_bytes(None);
            assert!(!c2.contains(1));
            let c3 = Arc::clone(&c2);
            let seg3 = seg2.clone();
            *writer.lock().unwrap() = Some(std::thread::spawn(move || c3.put(1, &seg3)));
            half_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        };
        // `Fn` 'static demandé : le crochet passe par un canal vers ce fil.
        let (call_tx, call_rx) = mpsc::channel::<mpsc::Sender<()>>();
        let call_tx = std::sync::Mutex::new(call_tx);
        cache.set_read_hook(Some(Box::new(move || {
            let (done_tx, done_rx) = mpsc::channel();
            let _ = call_tx.lock().unwrap().send(done_tx);
            let _ = done_rx.recv_timeout(Duration::from_secs(20));
        })));
        s.spawn(move || {
            if let Ok(done) = call_rx.recv_timeout(Duration::from_secs(20)) {
                hook();
                let _ = done.send(());
            }
        });
        let mut buf = vec![0u8; seg.len()];
        let got = cache.read_at(1, 0, &mut buf).unwrap();
        // Absent (le lecteur relira par le réseau) ou complet, jamais tronqué.
        match got {
            None => {}
            Some(n) => {
                assert_eq!(
                    n,
                    seg.len(),
                    "lecture tronquée d'un fichier en cours d'écriture"
                );
                assert_eq!(buf, seg);
            }
        }
        assert_eq!(
            got, None,
            "le nom définitif n'existe pas pendant l'écriture"
        );
        cache.set_read_hook(None);
    });
    go_tx.send(()).unwrap();
    let h = writer.lock().unwrap().take().unwrap();
    h.join().unwrap().unwrap();
    cache.set_write_hook(None);
    let mut buf = vec![0u8; seg.len()];
    assert_eq!(cache.read_at(1, 0, &mut buf).unwrap(), Some(seg.len()));
    assert_eq!(buf, seg);
    // Aucun fichier temporaire laissé.
    let left: Vec<String> = fs::read_dir(cache.dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, vec!["1.seg".to_owned()]);
}

#[ma_trace::covers("WORK.MAX.01")]
#[test]
fn usage_separates_instance_bytes() {
    let d = private_tempdir();
    let ws = open(d.path());
    let other = open(d.path());
    let oc = other.create_seg_cache().unwrap();
    oc.put(1, &pattern(3000, 1)).unwrap();
    let cache = ws.create_seg_cache().unwrap();
    cache.put(1, &pattern(1000, 1)).unwrap();
    let u = ws.usage().unwrap();
    assert_eq!(u.used_bytes, 4000);
    assert_eq!(u.instance_bytes, 1000);
}

/// Revue de la Tâche 5 (N1) : la place réservée par une écriture en cours compte dans la borne ;
/// une 2e mise en cache qui la dépasserait est refusée, et la même clé n'est pas réservée deux fois.
#[ma_trace::covers("WORK.MAX.01")]
#[ma_trace::covers("SEG.TABLE.04")]
#[test]
fn in_flight_reservations_count_against_the_bound() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    let d = private_tempdir();
    let ws = open(d.path());
    ws.set_max_bytes(Some(10 * MIB));
    let cache = ws.create_seg_cache().unwrap();
    let (half_tx, half_rx) = mpsc::channel::<()>();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let go_rx = std::sync::Mutex::new(go_rx);
    let once = AtomicBool::new(false);
    cache.set_write_hook(Some(Box::new(move || {
        if once.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = half_tx.send(());
        let _ = go_rx.lock().unwrap().recv_timeout(Duration::from_secs(10));
    })));
    let c1 = Arc::clone(&cache);
    let first = std::thread::spawn(move || c1.put(1, &pattern(mib(8.0), 1)));
    half_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    // 8 Mio réservés : 8 de plus dépasseraient 10 Mio.
    assert!(matches!(
        cache.put(2, &pattern(mib(8.0), 2)),
        Err(StoreError::WorkspaceFull)
    ));
    // Même clé déjà en cours d'écriture : rien de réservé ni d'écrit en double.
    cache.put(1, &pattern(mib(8.0), 1)).unwrap();
    assert!(!cache.contains(1));
    // Les réservations ne font jamais conclure au dépassement (bases seules en deçà).
    assert!(!ws.over_budget());
    assert_eq!(ws.usage().unwrap().instance_bytes, 8 * MIB);
    go_tx.send(()).unwrap();
    first.join().unwrap().unwrap();
    cache.set_write_hook(None);
    assert!(cache.contains(1) && !cache.contains(2));
    assert!(cache.bytes() <= 10 * MIB);
    assert!(ws.usage().unwrap().used_bytes <= 10 * MIB);
    // Une fois l'écriture finie, la place libérable sert : 2 remplace 1.
    cache.put(2, &pattern(mib(8.0), 2)).unwrap();
    assert!(cache.contains(2) && !cache.contains(1));
    assert!(cache.bytes() <= 10 * MIB);
}
