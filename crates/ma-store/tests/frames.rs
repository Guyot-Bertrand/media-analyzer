//! Table d'images compacte (`FrameIndex`) et détail en base (`put_frames`, `frame_row`).
#![allow(clippy::cast_precision_loss)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ma_core::{FrameEntry, Leading, PictureType, RapKind};
use ma_store::{
    Detail, FrameIndex, MAX_BATCH_ROWS, MAX_UNCOMMITTED_BATCHES, ReadLane, Store, StoreError,
    StoreOptions, WRITE_QUEUE, Workspace,
};
use proptest::prelude::*;

fn store(opts: StoreOptions) -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w.create_store(opts).unwrap();
    (w, s)
}

const PICTURES: [PictureType; 3] = [PictureType::I, PictureType::P, PictureType::B];
const LEADINGS: [Leading; 3] = [Leading::None, Leading::Skippable, Leading::Decodable];

fn rap(k: u8, span: u32) -> RapKind {
    match k % 10 {
        0 => RapKind::None,
        1 => RapKind::Idr,
        2 => RapKind::Cra,
        3 => RapKind::Bla,
        4 => RapKind::Recovery {
            pres_span: span,
            broken_link: false,
            exact: true,
        },
        5 => RapKind::Intra { closed_gop: false },
        6 => RapKind::Intra { closed_gop: true },
        k => RapKind::Recovery {
            pres_span: span,
            broken_link: k != 8,
            exact: k == 7,
        },
    }
}

/// Entrées en ordre de décodage et `by_pres` (`pres_idx` → `decode_idx`) d'une permutation.
fn from_permutation(pres_of: &[u32], kinds: &[u8], pts0: i64) -> (Vec<FrameEntry>, Vec<u32>) {
    let mut by_pres = vec![0u32; pres_of.len()];
    let entries = pres_of
        .iter()
        .enumerate()
        .map(|(d, &p)| {
            let d32 = u32::try_from(d).unwrap();
            by_pres[p as usize] = d32;
            let k = kinds[d % kinds.len()];
            FrameEntry {
                decode_idx: d32,
                pres_idx: p,
                pts: pts0 + i64::from(p) * 3600,
                picture: PICTURES[usize::from(k % 3)],
                rap: rap(k / 3, u32::from(k) * 7),
                leading: LEADINGS[usize::from(k / 21 % 3)],
                start_lost: false,
            }
        })
        .collect();
    (entries, by_pres)
}

/// Pousse `entries` et `by_pres` par morceaux de `chunk` (lignes de 4 octets : le `decode_idx`).
fn push_all(fi: &mut FrameIndex, entries: &[FrameEntry], by_pres: &[u32], chunk: usize) {
    let n = entries.len();
    let mut i = 0;
    while i < n {
        let j = (i + chunk).min(n);
        let rows: Vec<u8> = (i..j)
            .flat_map(|d| u32::try_from(d).unwrap().to_le_bytes())
            .collect();
        // `by_pres` publié jusqu'au même rang (assez pour l'aller-retour de stockage).
        fi.push(&entries[i..j], &by_pres[i..j], &rows, 0).unwrap();
        i = j;
    }
}

fn check(fi: &FrameIndex, entries: &[FrameEntry], by_pres: &[u32]) {
    assert_eq!(fi.published() as usize, entries.len());
    for e in entries {
        assert_eq!(fi.entry(e.decode_idx), Some(*e));
    }
    for (p, &d) in by_pres.iter().enumerate() {
        assert_eq!(
            fi.decode_idx_of(u32::try_from(p).unwrap()),
            Some(d),
            "rang {p}"
        );
    }
    let n = u32::try_from(entries.len()).unwrap();
    assert_eq!(fi.entry(n), None);
    assert_eq!(fi.decode_idx_of(n), None);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn frame_index_roundtrip(
        n in 1usize..=10_000,
        seeds in proptest::collection::vec(any::<u64>(), 1..64),
        kinds in proptest::collection::vec(any::<u8>(), 1..64),
        chunk in 1usize..3000,
        far in any::<prop::sample::Index>(),
        recovery in any::<prop::sample::Index>(),
        pts0 in -1_000_000_000i64..1_000_000_000,
    ) {
        // Permutation de présentation aléatoire dans des fenêtres de 16.
        let mut pres_of: Vec<u32> = (0..u32::try_from(n).unwrap()).collect();
        for (w, win) in pres_of.chunks_mut(16).enumerate() {
            let mut s = seeds[w % seeds.len()] ^ (w as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            for i in (1..win.len()).rev() {
                s ^= s << 13; s ^= s >> 7; s ^= s << 17;
                win.swap(i, usize::try_from(s % (i as u64 + 1)).unwrap());
            }
        }
        let (mut entries, mut by_pres) = from_permutation(&pres_of, &kinds, pts0);
        // Écart de 40 000 (hors `i16`) dans les deux sens, et `Recovery` de 70 000 images.
        let f = far.index(n);
        entries[f].pres_idx += 40_000;
        by_pres[f] += 40_000;
        entries[recovery.index(n)].rap = RapKind::Recovery { pres_span: 70_000, broken_link: false, exact: true };
        let mut fi = FrameIndex::new(0x100, 4);
        push_all(&mut fi, &entries, &by_pres, chunk);
        check(&fi, &entries, &by_pres);
    }
}

/// Type inconnu et début perdu tiennent dans l'octet d'étiquette, sans toucher au point d'accès ni
/// aux voisines ; une entrée au début perdu n'est plus dite image de tête.
#[test]
fn compact_table_keeps_unknown_and_lost() {
    let mut entries = Vec::new();
    for k in 0..10u8 {
        for picture in [
            PictureType::I,
            PictureType::P,
            PictureType::B,
            PictureType::Unknown,
        ] {
            for leading in LEADINGS {
                for start_lost in [false, true] {
                    let d = u32::try_from(entries.len()).unwrap();
                    entries.push(FrameEntry {
                        decode_idx: d,
                        pres_idx: d,
                        pts: i64::from(d) * 3600,
                        picture,
                        rap: rap(k, 5),
                        leading,
                        start_lost,
                    });
                }
            }
        }
    }
    let by_pres: Vec<u32> = (0..u32::try_from(entries.len()).unwrap()).collect();
    let mut fi = FrameIndex::new(0x100, 4);
    push_all(&mut fi, &entries, &by_pres, 7);
    for e in &mut entries {
        if e.start_lost {
            e.leading = Leading::None;
        }
    }
    check(&fi, &entries, &by_pres);
}

/// Permutation cohérente avec un écart réel de 40 000 : l'image décodée en premier est présentée
/// au rang 40 000.
#[test]
fn far_presentation_roundtrip() {
    let n = 50_000u32;
    let pres_of: Vec<u32> = (0..n)
        .map(|d| match d {
            0 => 40_000,
            1..=40_000 => d - 1,
            _ => d,
        })
        .collect();
    let (entries, by_pres) = from_permutation(&pres_of, &[0, 1, 2, 3, 13, 40, 62], 0);
    let mut fi = FrameIndex::new(0x100, 4);
    push_all(&mut fi, &entries, &by_pres, 4096);
    check(&fi, &entries, &by_pres);
    assert_eq!(fi.decode_idx_of(40_000), Some(0));
    assert_eq!(fi.entry(0).unwrap().pres_idx, 40_000);
    assert_eq!(fi.last_pts(), Some(i64::from(n - 1) * 3600));
}

#[test]
fn empty_index_has_nothing() {
    let fi = FrameIndex::new(7, 80);
    assert_eq!(fi.published(), 0);
    assert_eq!(fi.entry(0), None);
    assert_eq!(fi.decode_idx_of(0), None);
    assert_eq!(fi.last_pts(), None);
    assert_eq!(fi.detail(0), Detail::Absent);
    assert_eq!(fi.track(), 7);
    assert_eq!(fi.row_len(), 80);
    assert_eq!(fi.pending_bytes(), 0);
}

/// Table d'un million d'images, un RAP toutes les 50 ; tout est validé (C8 : `committed =
/// published`, la traîne ne retient rien). Rend les octets par image.
fn compact_bytes_per_frame(rap: RapKind) -> f64 {
    const N: u32 = 1_000_000;
    let mut fi = FrameIndex::new(0x100, 80);
    let row = vec![0u8; 80 * 8192];
    let mut d = 0u32;
    while d < N {
        let k = 8192.min(N - d);
        let entries: Vec<FrameEntry> = (d..d + k)
            .map(|i| FrameEntry {
                decode_idx: i,
                pres_idx: i,
                pts: i64::from(i) * 3600,
                picture: PictureType::P,
                rap: if i % 50 == 0 { rap } else { RapKind::None },
                leading: Leading::None,
                start_lost: false,
            })
            .collect();
        let by_pres: Vec<u32> = (d..d + k).collect();
        fi.push(&entries, &by_pres, &row[..80 * k as usize], d + k)
            .unwrap();
        d += k;
    }
    assert_eq!(fi.published(), N);
    assert_eq!(fi.pending_bytes(), 0);
    assert_eq!(fi.entry(N - 1).unwrap().pts, i64::from(N - 1) * 3600);
    assert_eq!(fi.entry(50).unwrap().rap, rap);
    assert_eq!(fi.last_pts(), Some(i64::from(N - 1) * 3600));
    let per_frame = fi.heap_bytes() as f64 / f64::from(N);
    eprintln!(
        "{rap:?} : heap_bytes = {} ({per_frame:.2} o/image)",
        fi.heap_bytes()
    );
    per_frame
}

#[test]
fn frame_index_is_compact() {
    let idr = compact_bytes_per_frame(RapKind::Idr);
    assert!(idr <= 16.0, "{idr} octets/image");
    // Un `Recovery` par GOP : une entrée de carte creuse (majorée à 32 octets) toutes les 50 images.
    let recovery = compact_bytes_per_frame(RapKind::Recovery {
        pres_span: 3,
        broken_link: false,
        exact: true,
    });
    assert!(recovery <= 16.0, "{recovery} octets/image");
    assert!(recovery > idr);
}

#[test]
fn push_rejects_inconsistent_rows() {
    let mut fi = FrameIndex::new(1, 8);
    let (e, p) = simple_entries(0, 3);
    for bad in [vec![0u8; 23], vec![0u8; 25], Vec::new()] {
        let len = bad.len();
        assert!(matches!(
            fi.push(&e, &p, &bad, 0),
            Err(StoreError::BadRowLength { len: l, row_len: 8 }) if l == len
        ));
    }
    // Rien n'a été ajouté.
    assert_eq!(fi.published(), 0);
    assert_eq!(fi.decode_idx_of(0), None);
    fi.push(&e, &p, &[7u8; 24], 0).unwrap();
    assert_eq!(fi.detail(2), Detail::Tail(vec![7; 8]));
}

#[test]
fn frame_index_overflow_is_an_error() {
    let (_w, s) = store(StoreOptions::default());
    assert!(matches!(
        s.put_frames(1, u32::MAX, 8, rows_of(0, 1, 8)),
        Err(StoreError::FrameIndexOverflow)
    ));
    // Dernier rang représentable : accepté.
    s.put_frames(1, u32::MAX - 1, 8, rows_of(0, 1, 8)).unwrap();
    s.flush().unwrap();
    assert_eq!(
        s.frame_row(1, u32::MAX - 1).unwrap(),
        Some(rows_of(0, 1, 8))
    );
}

/// Important 1 (tour 1) : des lots validés hors de l'ordre rejoignent le préfixe quand le trou se
/// comble, et la traîne est alors libérée.
#[test]
fn out_of_order_batches_join_the_prefix() {
    const T: u32 = 0x100;
    let (_w, s) = store(StoreOptions::default());
    let mut fi = FrameIndex::new(T, 8);
    let (e, p) = simple_entries(0, 30);
    fi.push(&e, &p, &rows_of(0, 30, 8), 0).unwrap();
    s.put_frames(T, 20, 8, rows_of(20, 10, 8)).unwrap();
    s.put_frames(T, 10, 8, rows_of(10, 5, 8)).unwrap();
    s.flush().unwrap();
    assert_eq!(s.committed_frames(T), 0);
    assert_eq!(s.frame_gaps(T), 2);
    s.put_frames(T, 0, 8, rows_of(0, 10, 8)).unwrap();
    s.flush().unwrap();
    assert_eq!(s.committed_frames(T), 15);
    assert_eq!(s.frame_gaps(T), 1);
    s.put_frames(T, 15, 8, rows_of(15, 5, 8)).unwrap();
    s.flush().unwrap();
    assert_eq!(s.committed_frames(T), 30);
    assert_eq!(s.frame_gaps(T), 0);
    fi.release_committed(s.committed_frames(T));
    assert_eq!(fi.pending_bytes(), 0);
    assert_eq!(fi.detail(29), Detail::Stored);
    assert_eq!(s.frame_row(T, 12).unwrap(), Some(rows_of(12, 1, 8)));
}

/// Un trou jamais comblé : le préfixe s'arrête au trou, les lots suivants forment une seule plage
/// (bornée) et le trou est visible par `frame_gaps`.
#[test]
fn unfilled_gap_stays_bounded_and_visible() {
    let (_w, s) = store(StoreOptions::default());
    s.put_frames(4, 0, 8, rows_of(0, 10, 8)).unwrap();
    for b in 0..50u32 {
        let first = 11 + b * 10;
        s.put_frames(4, first, 8, rows_of(first, 10, 8)).unwrap();
    }
    s.flush().unwrap();
    assert_eq!(s.committed_frames(4), 10);
    assert_eq!(s.frame_gaps(4), 1);
    assert_eq!(s.frame_gaps(5), 0);
}

fn rows_of(first: u32, n: u32, row_len: usize) -> Vec<u8> {
    (first..first + n)
        .flat_map(|i| {
            let mut r = vec![0u8; row_len];
            r[..4].copy_from_slice(&i.to_le_bytes());
            r[row_len - 1] = 0xAB;
            r
        })
        .collect()
}

fn simple_entries(first: u32, n: u32) -> (Vec<FrameEntry>, Vec<u32>) {
    let e = (first..first + n)
        .map(|i| FrameEntry {
            decode_idx: i,
            pres_idx: i,
            pts: i64::from(i),
            picture: PictureType::I,
            rap: RapKind::Idr,
            leading: Leading::None,
            start_lost: false,
        })
        .collect();
    (e, (first..first + n).collect())
}

#[test]
fn detail_comes_from_tail_until_committed() {
    const T: u32 = 0x100;
    const LEN: usize = 80;
    let (_w, s) = store(StoreOptions::default());
    let mut fi = FrameIndex::new(T, LEN);
    let rows = rows_of(0, 100, LEN);
    let (e, p) = simple_entries(0, 100);
    // C14 : publication en mémoire d'abord, envoi à l'écrivain ensuite.
    fi.push(&e, &p, &rows, s.committed_frames(T)).unwrap();
    assert_eq!(fi.detail(5), Detail::Tail(rows[5 * LEN..6 * LEN].to_vec()));
    assert_eq!(fi.detail(100), Detail::Absent);
    assert!(fi.pending_bytes() >= 100 * LEN);
    assert_eq!(s.committed_frames(T), 0);
    s.put_frames(T, 0, LEN, rows.clone()).unwrap();
    s.flush().unwrap();
    assert_eq!(s.committed_frames(T), 100);
    assert_eq!(s.committed_frames(T + 1), 0);
    let rows2 = rows_of(100, 10, LEN);
    let (e2, p2) = simple_entries(100, 10);
    fi.push(&e2, &p2, &rows2, s.committed_frames(T)).unwrap();
    assert_eq!(fi.detail(5), Detail::Stored);
    assert_eq!(fi.detail(99), Detail::Stored);
    assert_eq!(
        fi.detail(105),
        Detail::Tail(rows2[5 * LEN..6 * LEN].to_vec())
    );
    assert_eq!(
        s.frame_row(T, 5).unwrap(),
        Some(rows[5 * LEN..6 * LEN].to_vec())
    );
    assert_eq!(s.frame_row(T, 100).unwrap(), None);
    assert_eq!(s.frame_row(T + 1, 5).unwrap(), None);
    // Même détail sur les autres voies (requêtes, analyses : `TsIndex::frame_at`).
    for lane in [ReadLane::Query, ReadLane::Analysis] {
        assert_eq!(
            s.frame_row_on(lane, T, 5).unwrap(),
            s.frame_row(T, 5).unwrap()
        );
        assert_eq!(s.frame_row_on(lane, T, 100).unwrap(), None);
    }
    // C8 : après la dernière validation, la traîne est libérée.
    s.put_frames(T, 100, LEN, rows2).unwrap();
    s.flush().unwrap();
    fi.release_committed(s.committed_frames(T));
    assert_eq!(fi.pending_bytes(), 0);
    assert_eq!(fi.detail(105), Detail::Stored);
}

#[test]
fn committed_before_push_is_not_kept_in_tail() {
    let (_w, s) = store(StoreOptions::default());
    let mut fi = FrameIndex::new(1, 8);
    let rows = rows_of(0, 20, 8);
    s.put_frames(1, 0, 8, rows.clone()).unwrap();
    s.flush().unwrap();
    let (e, p) = simple_entries(0, 20);
    fi.push(&e, &p, &rows, s.committed_frames(1)).unwrap();
    assert_eq!(fi.pending_bytes(), 0);
    assert_eq!(fi.detail(19), Detail::Stored);
}

#[test]
fn large_batches_are_split() {
    let (_w, s) = store(StoreOptions::default());
    let n = u32::try_from(2 * MAX_BATCH_ROWS + 5).unwrap();
    s.put_frames(3, 0, 8, rows_of(0, n, 8)).unwrap();
    s.flush().unwrap();
    assert_eq!(s.committed_frames(3), n);
    assert_eq!(s.frame_row(3, n - 1).unwrap(), Some(rows_of(n - 1, 1, 8)));
    let st = s.writer_stats();
    assert_eq!(st.rows, u64::from(n));
    assert!(st.commits >= 1);
}

#[test]
fn bad_row_length_is_an_error() {
    let (_w, s) = store(StoreOptions::default());
    assert!(matches!(
        s.put_frames(1, 0, 8, vec![0; 12]),
        Err(StoreError::BadRowLength {
            len: 12,
            row_len: 8
        })
    ));
    assert!(matches!(
        s.put_frames(1, 0, 0, vec![]),
        Err(StoreError::BadRowLength { len: 0, row_len: 0 })
    ));
    // Lot vide : rien à faire.
    s.put_frames(1, 0, 8, Vec::new()).unwrap();
    s.flush().unwrap();
    assert_eq!(s.committed_frames(1), 0);
}

/// Attend que `counter` cesse d'augmenter (inchangé pendant 3 relevés de 10 ms), au plus
/// `deadline` ; rend la dernière valeur.
fn settle(counter: &AtomicUsize, deadline: Duration) -> usize {
    let t = Instant::now();
    let (mut last, mut stable) = (counter.load(Ordering::SeqCst), 0);
    while stable < 3 && t.elapsed() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        let n = counter.load(Ordering::SeqCst);
        if n == last {
            stable += 1;
        } else {
            (last, stable) = (n, 0);
        }
    }
    last
}

/// Expéditeur de `total` lots d'une ligne sur la piste `track` ; compte les lots acceptés et
/// rend la première erreur.
fn spawn_sender(
    s: &Arc<Store>,
    track: u32,
    total: u32,
) -> (
    Arc<AtomicUsize>,
    std::thread::JoinHandle<Option<StoreError>>,
) {
    let accepted = Arc::new(AtomicUsize::new(0));
    let handle = {
        let (s, accepted) = (Arc::clone(s), Arc::clone(&accepted));
        std::thread::spawn(move || {
            for i in 0..total {
                if let Err(e) = s.put_frames(track, i, 8, rows_of(i, 1, 8)) {
                    return Some(e);
                }
                accepted.fetch_add(1, Ordering::SeqCst);
            }
            None
        })
    };
    (accepted, handle)
}

#[test]
fn queue_is_bounded() {
    let (_w, s) = store(StoreOptions {
        commit_delay: Duration::from_millis(200),
        ..StoreOptions::default()
    });
    let (accepted, sender) = spawn_sender(&s, 9, 40);
    // L'expéditeur se bloque sur la file pleine pendant le `commit_delay` de la 1re validation.
    let n = settle(&accepted, Duration::from_millis(150));
    // Lu après `n` : ne peut que réduire l'écart (pas de faux échec si une validation a eu lieu).
    let c = s.committed_frames(9) as usize;
    assert!(n < 40, "{n} lots acceptés : l'envoi n'a pas bloqué");
    // C7 : acceptés et non validés ≤ file (WRITE_QUEUE) + lots de la transaction en cours.
    assert!(
        n - c.min(n) <= MAX_UNCOMMITTED_BATCHES,
        "{n} lots acceptés, {c} validés"
    );
    assert!(sender.join().unwrap().is_none());
    s.flush().unwrap();
    assert_eq!(s.committed_frames(9), 40);
    let st = s.writer_stats();
    assert_eq!(st.rows, 40);
    assert!(st.commits >= 3, "{st:?}");
    assert!(st.max_queue >= 1 && st.max_queue <= WRITE_QUEUE, "{st:?}");
    assert!(st.busy > Duration::ZERO);
}

/// C14 : pendant un `commit_delay` long, le détail publié et le détail validé se lisent tout de
/// suite (la navigation n'attend jamais l'écrivain).
#[test]
fn reads_do_not_wait_for_the_writer() {
    const T: u32 = 0x100;
    let (_w, s) = store(StoreOptions {
        commit_delay: Duration::from_millis(1500),
        ..StoreOptions::default()
    });
    let mut fi = FrameIndex::new(T, 8);
    let (e, p) = simple_entries(0, 10);
    fi.push(&e, &p, &rows_of(0, 10, 8), 0).unwrap();
    s.put_frames(T, 0, 8, rows_of(0, 10, 8)).unwrap();
    s.flush().unwrap();
    // Lot suivant : publié, puis envoyé ; l'écrivain le valide puis attend 1,5 s.
    let (e2, p2) = simple_entries(10, 10);
    fi.push(&e2, &p2, &rows_of(10, 10, 8), s.committed_frames(T))
        .unwrap();
    s.put_frames(T, 10, 8, rows_of(10, 10, 8)).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let t = Instant::now();
    assert_eq!(fi.detail(15), Detail::Tail(rows_of(15, 1, 8)));
    assert_eq!(fi.detail(5), Detail::Stored);
    assert_eq!(s.frame_row(T, 5).unwrap(), Some(rows_of(5, 1, 8)));
    assert!(s.committed_frames(T) == 10, "validation pas encore publiée");
    assert!(
        t.elapsed() < Duration::from_millis(200),
        "{:?}",
        t.elapsed()
    );
}

#[test]
fn put_after_discard_is_an_error() {
    let (_w, s) = store(StoreOptions::default());
    s.put_frames(1, 0, 8, rows_of(0, 1, 8)).unwrap();
    s.discard();
    assert!(matches!(
        s.put_frames(1, 1, 8, rows_of(1, 1, 8)),
        Err(StoreError::Discarded)
    ));
    assert!(matches!(s.put_pcrs(Vec::new()), Err(StoreError::Discarded)));
    assert!(matches!(
        s.put_tracks(Vec::new()),
        Err(StoreError::Discarded)
    ));
    assert!(matches!(
        s.put_units(Vec::new(), Vec::new()),
        Err(StoreError::Discarded)
    ));
    assert!(matches!(s.flush(), Err(StoreError::Discarded)));
    assert!(matches!(s.frame_row(1, 0), Err(StoreError::Discarded)));
    for lane in [ReadLane::Query, ReadLane::Analysis] {
        assert!(matches!(
            s.frame_row_on(lane, 1, 0),
            Err(StoreError::Discarded)
        ));
    }
    assert!(matches!(s.pcrs(1, 0, u64::MAX), Err(StoreError::Discarded)));
    assert!(matches!(s.tracks(), Err(StoreError::Discarded)));
}

/// C12 : `discard` réveille l'écrivain (attente de `commit_delay` interrompue) et les envois
/// bloqués sur la file pleine.
#[test]
fn discard_wakes_the_writer_and_blocked_senders() {
    let (_w, s) = store(StoreOptions {
        commit_delay: Duration::from_secs(5),
        ..StoreOptions::default()
    });
    let (accepted, sender) = spawn_sender(&s, 2, 100);
    // L'expéditeur est réellement bloqué : le compte ne bouge plus, loin des 100 lots.
    let n = settle(&accepted, Duration::from_secs(2));
    assert!(n < 100 && !sender.is_finished(), "{n} lots acceptés");
    let t = Instant::now();
    s.discard();
    let err = sender.join().unwrap();
    assert!(matches!(err, Some(StoreError::Discarded)), "{err:?}");
    assert!(
        t.elapsed() < Duration::from_millis(500),
        "{:?}",
        t.elapsed()
    );
}
