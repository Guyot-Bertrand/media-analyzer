//! Jeux de paramètres vidéo en base (Tâche 10 de M4) : une ligne par changement de contenu,
//! jeux en vigueur à une image, octets conservés tels quels.
#![allow(clippy::assert_is_empty, clippy::cast_possible_truncation)]

use std::sync::Arc;

use ma_core::ParamKind;
use ma_store::{ParamSetRow, ReadLane, Store, StoreOptions, Workspace};

fn store() -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w.create_store(StoreOptions::default()).unwrap();
    (w, s)
}

fn row(
    track: u32,
    serial: u32,
    kind: ParamKind,
    id: u8,
    dep: Option<u32>,
    decode_idx: u32,
) -> ParamSetRow {
    ParamSetRow {
        track,
        serial,
        kind,
        id,
        dep,
        decode_idx,
        offset: u64::from(serial) * 188 + 4_000_000_000,
        bytes: vec![serial as u8, id, 0xAB],
    }
}

fn serials(rows: &[ParamSetRow]) -> Vec<u32> {
    rows.iter().map(|r| r.serial).collect()
}

/// SPS 0 (image 0), PPS 0 (image 0, dépend du SPS 0), SPS 0 redéfini (image 50), PPS 1 (image 60,
/// dépend du SPS redéfini).
fn history(t: u32) -> Vec<ParamSetRow> {
    vec![
        row(t, 0, ParamKind::Sps, 0, None, 0),
        row(t, 1, ParamKind::Pps, 0, Some(0), 0),
        row(t, 2, ParamKind::Sps, 0, None, 50),
        row(t, 3, ParamKind::Pps, 1, Some(2), 60),
    ]
}

#[test]
fn param_sets_in_force_follow_the_frame() {
    let (_w, s) = store();
    let t = 0x100;
    s.put_param_sets(history(t)).unwrap();
    s.flush().unwrap();
    assert_eq!(serials(&s.param_sets_at(t, 0).unwrap()), [0, 1]);
    assert_eq!(serials(&s.param_sets_at(t, 49).unwrap()), [0, 1]);
    // Le SPS 0 d'origine reste : le PPS 0 le cite par son `dep`.
    assert_eq!(serials(&s.param_sets_at(t, 50).unwrap()), [0, 1, 2]);
    assert_eq!(serials(&s.param_sets_at(t, 59).unwrap()), [0, 1, 2]);
    assert_eq!(serials(&s.param_sets_at(t, 60).unwrap()), [0, 1, 2, 3]);
    assert_eq!(
        serials(&s.param_sets_at(t, u32::MAX).unwrap()),
        [0, 1, 2, 3]
    );
    // Une autre piste ne voit rien.
    assert!(s.param_sets_at(t + 1, 60).unwrap().is_empty());
}

#[test]
fn param_sets_at_before_any_set_is_empty() {
    let (_w, s) = store();
    assert!(s.param_sets_at(1, 0).unwrap().is_empty());
    s.put_param_sets(vec![row(1, 0, ParamKind::Sps, 0, None, 10)])
        .unwrap();
    s.flush().unwrap();
    assert!(s.param_sets_at(1, 9).unwrap().is_empty());
    assert_eq!(serials(&s.param_sets_at(1, 10).unwrap()), [0]);
}

/// Un PPS reçu avant son SPS (`dep` absent) : aucune ligne citée, aucune erreur.
#[test]
fn pps_without_dependency_is_returned_alone() {
    let (_w, s) = store();
    s.put_param_sets(vec![
        row(1, 0, ParamKind::Pps, 3, None, 0),
        row(1, 1, ParamKind::Sps, 0, None, 5),
    ])
    .unwrap();
    s.flush().unwrap();
    assert_eq!(serials(&s.param_sets_at(1, 0).unwrap()), [0]);
    assert_eq!(serials(&s.param_sets_at(1, 5).unwrap()), [0, 1]);
}

/// Un genre et un identifiant donnent chacun leur ligne en vigueur (VPS, SPS, PPS d'un même
/// numéro ne se masquent pas) ; la ligne la plus récente masque les plus anciennes sans citation.
#[test]
fn kinds_and_ids_are_independent() {
    let (_w, s) = store();
    s.put_param_sets(vec![
        row(1, 0, ParamKind::Vps, 0, None, 0),
        row(1, 1, ParamKind::Sps, 0, Some(0), 0),
        row(1, 2, ParamKind::Pps, 0, Some(1), 0),
        row(1, 3, ParamKind::Pps, 0, Some(1), 7),
        row(1, 4, ParamKind::Mpeg2Sequence, 0, None, 9),
        row(1, 5, ParamKind::Mpeg2Gop, 0, None, 9),
    ])
    .unwrap();
    s.flush().unwrap();
    assert_eq!(serials(&s.param_sets_at(1, 6).unwrap()), [0, 1, 2]);
    assert_eq!(serials(&s.param_sets_at(1, 7).unwrap()), [0, 1, 3]);
    assert_eq!(serials(&s.param_sets_at(1, 9).unwrap()), [0, 1, 3, 4, 5]);
}

#[test]
fn param_set_bytes_roundtrip() {
    let (_w, s) = store();
    let bytes: Vec<u8> = (0..65_536u32).map(|i| (i * 31 % 251) as u8).collect();
    let mut r = row(2, 0, ParamKind::Sps, 31, None, u32::MAX);
    r.bytes.clone_from(&bytes);
    s.put_param_sets(vec![r.clone()]).unwrap();
    s.flush().unwrap();
    let got = s.param_sets_at(2, u32::MAX).unwrap();
    assert_eq!(got, [r]);
    assert_eq!(got[0].bytes, bytes);
    assert_eq!(got[0].offset, 4_000_000_000);
}

/// Plus de 8 192 lignes : envoi découpé en lots, ordre conservé.
#[test]
fn many_param_sets_are_split_in_batches() {
    let (_w, s) = store();
    let rows: Vec<ParamSetRow> = (0..9_000u32)
        .map(|n| row(1, n, ParamKind::Pps, (n % 256) as u8, None, n))
        .collect();
    s.put_param_sets(rows).unwrap();
    s.flush().unwrap();
    let got = s.param_sets_at(1, 8_999).unwrap();
    assert_eq!(got.len(), 256);
    assert!(got.windows(2).all(|w| w[0].serial < w[1].serial));
    assert_eq!(got.last().unwrap().serial, 8_999);
}

#[test]
fn param_sets_after_discard_is_an_error() {
    let (_w, s) = store();
    s.discard();
    assert!(s.put_param_sets(history(1)).is_err());
    assert!(s.param_sets_at(1, 0).is_err());
}

#[test]
fn param_sets_for_splits_before_and_own() {
    let (_w, s) = store();
    let t = 0x101;
    s.put_param_sets(vec![
        row(t, 0, ParamKind::Sps, 0, None, 0),
        row(t, 1, ParamKind::Pps, 0, Some(0), 0),
        row(t, 2, ParamKind::Sps, 0, None, 10),
        row(t, 3, ParamKind::Pps, 0, Some(2), 10),
    ])
    .unwrap();
    s.flush().unwrap();
    let reads = s.lane_reads(ReadLane::Query);
    let f = s.param_sets_for(ReadLane::Query, t, 10).unwrap();
    assert_eq!(serials(&f.before), [0, 1], "jeux de l'image 0");
    assert_eq!(serials(&f.own), [2, 3], "lignes de l'image 10");
    assert_eq!(s.lane_reads(ReadLane::Query), reads + 1, "une lecture");
    let f = s.param_sets_for(ReadLane::Query, t, 0).unwrap();
    assert!(f.before.is_empty());
    assert_eq!(serials(&f.own), [0, 1]);
    assert!(!f.truncated);
    let f = s.param_sets_for(ReadLane::Nav, t, 5).unwrap();
    assert_eq!((serials(&f.before), serials(&f.own)), (vec![0, 1], vec![]));
}

#[test]
fn param_sets_for_bounds_the_rows_of_an_entry() {
    let (_w, s) = store();
    let t = 0x102;
    let max = u32::try_from(ma_store::MAX_OWN_SETS).unwrap();
    // Image 3 : borne + 10 lignes ; image 4 : la borne exactement.
    s.put_param_sets(
        (0..2 * max + 10)
            .map(|i| {
                row(
                    t,
                    i,
                    ParamKind::Pps,
                    0,
                    None,
                    if i < max + 10 { 3 } else { 4 },
                )
            })
            .collect(),
    )
    .unwrap();
    s.flush().unwrap();
    let f = s.param_sets_for(ReadLane::Query, t, 3).unwrap();
    assert_eq!(f.own.len(), ma_store::MAX_OWN_SETS);
    assert_eq!(f.own.first().map(|r| r.serial), Some(0), "les premières");
    assert!(f.truncated, "coupe signalée");
    let full = s.param_sets_for(ReadLane::Query, t, 4).unwrap();
    assert_eq!(
        (full.own.len(), full.truncated),
        (ma_store::MAX_OWN_SETS, false)
    );
}

#[test]
fn param_sets_all_pages_in_stream_order() {
    let (_w, s) = store();
    let t = 0x103;
    s.put_param_sets(history(t)).unwrap();
    s.put_param_sets(history(t + 1)).unwrap();
    s.flush().unwrap();
    let all = s.param_sets_all(t, None, 10).unwrap();
    assert_eq!(
        all,
        history(t),
        "octets et positions compris, une seule piste"
    );
    let page = |after, limit| serials(&s.param_sets_all(t, after, limit).unwrap());
    assert_eq!(page(None, 3), [0, 1, 2]);
    assert_eq!(page(Some(2), 3), [3]);
    assert!(page(Some(3), 3).is_empty());
    assert!(page(Some(u64::MAX), 3).is_empty());
    assert!(s.param_sets_all(t + 2, None, 3).unwrap().is_empty());
}
