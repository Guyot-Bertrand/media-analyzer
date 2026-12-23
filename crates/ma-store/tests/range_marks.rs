//! LED des boîtes d'un MP4 (UI.BOX.01) : pire gravité et 1er message de chaque plage demandée,
//! sans plafond de positions (une page de 2 000 boîtes dont les messages tombent sur plus de
//! 10 000 positions garde la LED de ses dernières boîtes).

use std::sync::Arc;

use ma_core::{Family, Message, MessageSink, MsgDef, Severity};
use ma_store::{ReadLane, Store, StoreOptions, Workspace};
use ma_trace::covers;

const DEFS: [MsgDef; 2] = [
    MsgDef {
        id: "mp4-trun-data-out-of-mdat",
        params: &[],
    },
    MsgDef {
        id: "mp4-tfdt-gap",
        params: &[],
    },
];

fn store() -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w
        .create_store(StoreOptions {
            mute_after: None,
            ..StoreOptions::default()
        })
        .unwrap();
    (w, s)
}

#[test]
#[covers("UI.BOX.01")]
fn range_marks_are_not_capped() {
    let (_w, s) = store();
    let mut sink = s.message_sink();
    // 30 000 avertissements à des positions distinctes 0..30 000, puis une erreur à 29 999 ;
    // un message d'une autre famille dans la 2e plage, sans effet.
    for at in 0..30_000u64 {
        sink.push(Message::new(&DEFS[0], Severity::Warning, Family::Mp4, "Samples").at(at));
    }
    sink.push(Message::new(&DEFS[1], Severity::Error, Family::Mp4, "Samples").at(29_999));
    sink.push(Message::new(&DEFS[1], Severity::Error, Family::File, "mp4").at(40_000));
    sink.flush().unwrap();
    let ranges = vec![0..10, 10_000..20_000, 29_990..30_000, 35_000..50_000];
    let marks = s.range_marks(ReadLane::Query, ranges, Family::Mp4).unwrap();
    assert_eq!(marks.len(), 4);
    let m0 = marks[0].expect("1re plage");
    assert_eq!(m0.severity, Severity::Warning);
    let m2 = marks[2].expect("dernière plage, au-delà de 10 000 positions");
    assert_eq!(m2.severity, Severity::Error);
    assert!(m2.seq < m0.seq + 30_000);
    assert_eq!(marks[3], None);
}

/// Positions distinctes des messages d'une famille dans une plage, croissantes, bornées.
#[test]
#[covers("UI.BOX.01")]
fn mark_offsets_are_distinct_sorted_and_bounded() {
    let (_w, s) = store();
    let mut sink = s.message_sink();
    for at in [500u64, 100, 100, 300, 900] {
        sink.push(Message::new(&DEFS[0], Severity::Warning, Family::Mp4, "Samples").at(at));
    }
    sink.push(Message::new(&DEFS[1], Severity::Error, Family::File, "mp4").at(200));
    sink.flush().unwrap();
    let all = s
        .mark_offsets(ReadLane::Query, 0..1_000, Family::Mp4, 100)
        .unwrap();
    assert_eq!(all, [100, 300, 500, 900]);
    let some = s
        .mark_offsets(ReadLane::Query, 101..1_000, Family::Mp4, 2)
        .unwrap();
    assert_eq!(some, [300, 500]);
}
