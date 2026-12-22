//! Événements (SEG.EVENT) : écriture par l'écrivain, pages par `seq`, filtre d'un segment HLS
//! (événements d'octets dans sa plage virtuelle et événements de manifeste du segment), unités
//! alignées, bornes des champs.
#![allow(clippy::cast_possible_truncation)]

use std::sync::Arc;

use ma_store::{
    EventFilter, EventKind, EventRow, EventSource, MAX_EVENT_PAYLOAD, MAX_EVENT_TEXT, ReadLane,
    Store, StoreOptions, Workspace,
};

fn store() -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w.create_store(StoreOptions::default()).unwrap();
    (w, s)
}

/// Événement d'octets : section SCTE-35 du PID 0x1F4 à l'offset `offset`.
fn bytes_event(offset: u64) -> EventRow {
    EventRow {
        seq: 0,
        kind: EventKind::Scte35Section,
        source: EventSource::Bytes {
            offset,
            track: 0x1F4,
            seg: 0,
        },
        segment: None,
        pts: Some(i64::try_from(offset).unwrap()),
        time_s: None,
        duration_s: None,
        scheme: Some("urn:scte:scte35:2013:bin".into()),
        value: None,
        id: None,
        payload: vec![0xFC, 0x30, 0x11],
        payload_len: 3,
        placed: true,
    }
}

/// Événement de manifeste : `EXT-X-CUE-OUT` du segment `segment`.
fn manifest_event(line: u32, segment: u32) -> EventRow {
    EventRow {
        seq: 0,
        kind: EventKind::HlsCue,
        source: EventSource::ManifestLine { line },
        segment: Some(segment),
        pts: None,
        time_s: Some(f64::from(segment) * 2.0),
        duration_s: Some(30.0),
        scheme: None,
        value: Some("CUE-OUT".into()),
        id: None,
        payload: Vec::new(),
        payload_len: 0,
        placed: true,
    }
}

#[test]
fn events_roundtrip_and_page() {
    let (_w, s) = store();
    // 10 000 événements : un de manifeste sur 10 (segment = rang / 100), les autres d'octets
    // (offset = rang × 188).
    let rows: Vec<EventRow> = (0..10_000u32)
        .map(|i| {
            if i % 10 == 0 {
                manifest_event(i + 1, i / 100)
            } else {
                bytes_event(u64::from(i) * 188)
            }
        })
        .collect();
    s.put_events(rows).unwrap();
    s.flush().unwrap();
    assert_eq!(s.event_count(ReadLane::Query, None).unwrap(), 10_000);
    // Page de 200 à partir de `seq` 5 000 (rangs attribués à partir de 1, dans l'ordre d'envoi).
    let page = s.events(ReadLane::Query, 5_000, 200, None).unwrap();
    assert_eq!(page.len(), 200);
    assert_eq!(page[0].seq, 5_000);
    assert!(page.windows(2).all(|w| w[1].seq == w[0].seq + 1));
    // `seq` 5 000 = rang 4 999 : d'octets.
    assert_eq!(page[0], {
        let mut e = bytes_event(4_999 * 188);
        e.seq = 5_000;
        e
    });
    // `seq` 5 001 = rang 5 000 : de manifeste, segment 50.
    assert_eq!(page[1], {
        let mut e = manifest_event(5_001, 50);
        e.seq = 5_001;
        e
    });
    // Fin de la table.
    let tail = s.events(ReadLane::Query, 9_950, 200, None).unwrap();
    assert_eq!(tail.len(), 51);

    // Segment 50 : sa plage virtuelle couvre les rangs 5 000 à 5 099 (octets), plus ses
    // événements de manifeste (rangs 5 000, 5 010, … 5 090 ; ceux d'octets du même rang sont
    // absents).
    let f = EventFilter {
        segment: 50,
        bytes: 5_000 * 188..5_100 * 188,
    };
    let all = s
        .events(ReadLane::Query, 0, 1_000, Some(f.clone()))
        .unwrap();
    assert_eq!(all.len(), 100);
    assert_eq!(
        s.event_count(ReadLane::Query, Some(f.clone())).unwrap(),
        100
    );
    assert!(all.windows(2).all(|w| w[0].seq < w[1].seq));
    let manifest: Vec<_> = all
        .iter()
        .filter(|e| matches!(e.source, EventSource::ManifestLine { .. }))
        .collect();
    assert_eq!(manifest.len(), 10);
    assert!(manifest.iter().all(|e| e.segment == Some(50)));
    assert!(all.iter().all(|e| match e.source {
        EventSource::Bytes { offset, .. } => f.bytes.contains(&offset),
        EventSource::ManifestLine { .. } => true,
    }));
    // Page dans le filtre : à partir du `seq` du 41e, 20 lignes.
    let from = all[40].seq;
    let part = s.events(ReadLane::Query, from, 20, Some(f)).unwrap();
    assert_eq!(part, all[40..60]);
}

#[test]
fn events_at_aligned_units() {
    let (_w, s) = store();
    let mut id3 = bytes_event(1_880);
    id3.kind = EventKind::Id3;
    id3.source = EventSource::Bytes {
        offset: 1_880,
        track: 0x1F5,
        seg: 1,
    };
    s.put_events(vec![bytes_event(940), id3.clone(), bytes_event(1_880)])
        .unwrap();
    s.flush().unwrap();
    // Unités (piste, offset) : celle de 0x1F5 à 1 880 et une sans événement.
    let got = s
        .events_at(ReadLane::Nav, &[(0x1F5, 1_880), (0x1F4, 188)])
        .unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].kind, EventKind::Id3);
    assert_eq!(got[0].source, id3.source);
    assert_eq!(s.events_at(ReadLane::Nav, &[]).unwrap(), []);
    assert_eq!(
        s.event_offsets(ReadLane::Analysis, 0x1F4).unwrap(),
        [940, 1_880]
    );
}

#[test]
fn hostile_fields_are_bounded() {
    let (_w, s) = store();
    let mut e = bytes_event(0);
    e.payload = vec![0xAB; 100_000];
    e.payload_len = 0;
    e.scheme = Some("é".repeat(MAX_EVENT_TEXT));
    e.value = Some("v".repeat(10 * MAX_EVENT_TEXT));
    e.id = Some("i".repeat(MAX_EVENT_TEXT + 1));
    s.put_events(vec![e]).unwrap();
    s.flush().unwrap();
    let got = s.events(ReadLane::Query, 0, 10, None).unwrap();
    assert_eq!(got.len(), 1);
    let g = &got[0];
    assert_eq!(g.payload.len(), MAX_EVENT_PAYLOAD);
    // Taille d'origine gardée.
    assert_eq!(g.payload_len, 100_000);
    for t in [&g.scheme, &g.value, &g.id] {
        let t = t.as_ref().unwrap();
        assert!(t.len() <= MAX_EVENT_TEXT, "{}", t.len());
    }
    // Coupé à une frontière de caractère.
    assert!(g.scheme.as_ref().unwrap().chars().all(|c| c == 'é'));
}
