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
        timescale: None,
        unit: None,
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
        timescale: None,
        unit: None,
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
        EventSource::ManifestLine { .. } | EventSource::DashEvent { .. } => true,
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

/// Événements MP4 (Tâche 13) : `timescale` et `unit` relus ; rendus par le rang de leur unité
/// de la pseudo-piste (`events_of_units`), jamais par l'octet, non placés par rien ; plafond
/// appliqué sur toute la boucle, unités dédoublonnées, sans doublon de `seq`.
#[test]
fn mp4_events_by_unit_capped() {
    let (_w, s) = store();
    let mp4 = |unit: Option<u64>| {
        let mut e = bytes_event(500);
        e.kind = EventKind::Emib;
        e.source = EventSource::Bytes {
            offset: 500,
            track: 2,
            seg: 0,
        };
        e.timescale = Some(90_000);
        e.placed = unit.is_some();
        e.unit = unit;
        e
    };
    // Trois `emib` d'un même échantillon (offset 500) : unités 0 et 1 de la pseudo-piste, et un
    // non placé ; 10 TS de la même unité (0x1F4, 188).
    let mut rows = vec![mp4(Some(0)), mp4(Some(1)), mp4(None)];
    rows.extend((0..10).map(|_| bytes_event(188)));
    s.put_events(rows).unwrap();
    s.flush().unwrap();
    let all = s.events(ReadLane::Query, 0, 100, None).unwrap();
    assert_eq!(
        all[..3]
            .iter()
            .map(|e| (e.timescale, e.unit))
            .collect::<Vec<_>>(),
        [
            (Some(90_000), Some(0)),
            (Some(90_000), Some(1)),
            (Some(90_000), None)
        ]
    );
    assert_eq!(s.events_at(ReadLane::Query, &[(2, 500)]).unwrap(), []);
    let by_unit = s
        .events_of_units(ReadLane::Query, &[1, 0, 1, 7], 10)
        .unwrap();
    assert_eq!(by_unit.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(
        s.events_of_units(ReadLane::Query, &[0, 1], 1)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(s.events_of_units(ReadLane::Query, &[0], 0).unwrap(), []);
    let ts = s
        .events_at_most(ReadLane::Query, &[(0x1F4, 188), (0x1F4, 188), (2, 500)], 4)
        .unwrap();
    assert_eq!(ts.iter().map(|e| e.seq).collect::<Vec<_>>(), [4, 5, 6, 7]);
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

/// Liste des événements par temps (Tâche 19, report T13/T18) : instant affiché (PTS d'un événement
/// d'octets en 90 kHz, instant de la variante d'un événement de manifeste), sans instant en
/// dernier, `seq` à égalité ; rang d'un `seq` dans cet ordre (1er = 1), avec ou sans filtre.
#[test]
fn events_by_time_and_rank() {
    let (_w, s) = store();
    let at = |offset: u64, pts: Option<i64>| {
        let mut e = bytes_event(offset);
        e.pts = pts;
        e
    };
    let cue = |line: u32, time_s: Option<f64>| {
        let mut e = manifest_event(line, 0);
        e.time_s = time_s;
        e
    };
    s.put_events(vec![
        cue(1, Some(10.0)),        // seq 1 : 10 s
        at(188, Some(5 * 90_000)), // seq 2 : 5 s
        at(376, None),             // seq 3 : sans instant
        at(564, Some(2 * 90_000)), // seq 4 : 2 s
        cue(2, Some(2.0)),         // seq 5 : 2 s (après 4 à égalité)
        cue(3, None),              // seq 6 : sans instant
        at(752, Some(90_000 / 2)), // seq 7 : 0,5 s
    ])
    .unwrap();
    s.flush().unwrap();
    let seqs = |from: u64, count: u32, f: Option<EventFilter>| -> Vec<u64> {
        s.events_by_time(ReadLane::Query, from, count, f)
            .unwrap()
            .iter()
            .map(|e| e.seq)
            .collect()
    };
    assert_eq!(seqs(1, 10, None), [7, 4, 5, 2, 1, 3, 6]);
    assert_eq!(seqs(3, 2, None), [5, 2]);
    assert_eq!(seqs(8, 2, None), Vec::<u64>::new());
    let ranks: Vec<Option<u64>> = (1..=8)
        .map(|seq| s.event_time_rank(ReadLane::Query, seq, None).unwrap())
        .collect();
    assert_eq!(
        ranks,
        [
            Some(5),
            Some(4),
            Some(6),
            Some(2),
            Some(3),
            Some(7),
            Some(1),
            None
        ]
    );
    // Filtre d'un segment : octets 300..600 (seq 3 et 4) et manifeste du segment 0 (1, 5, 6).
    let f = EventFilter {
        segment: 0,
        bytes: 300..600,
    };
    assert_eq!(seqs(1, 10, Some(f.clone())), [4, 5, 1, 3, 6]);
    assert_eq!(
        s.event_time_rank(ReadLane::Query, 3, Some(f.clone()))
            .unwrap(),
        Some(4)
    );
    assert_eq!(
        s.event_time_rank(ReadLane::Query, 2, Some(f)).unwrap(),
        None
    );
}

/// Source d'un `Event` de MPD : chemin et ligne relus ; segment stocké, donc rendu par son filtre,
/// et jamais par l'octet.
#[test]
fn dash_event_round_trips() {
    let (_w, s) = store();
    let mut e = manifest_event(1, 3);
    e.kind = EventKind::DashEvent;
    e.source = EventSource::DashEvent {
        period: 1,
        stream: 2,
        event: u32::MAX,
        line: 40,
    };
    e.timescale = Some(1000);
    s.put_events(vec![e.clone(), manifest_event(2, 4)]).unwrap();
    s.flush().unwrap();
    e.seq = 1;
    let all = s.events(ReadLane::Query, 1, 10, None).unwrap();
    assert_eq!(all[0], e);
    assert!(matches!(all[1].source, EventSource::ManifestLine { .. }));
    let f = EventFilter {
        segment: 3,
        bytes: 0..u64::MAX,
    };
    assert_eq!(s.events(ReadLane::Query, 1, 10, Some(f)).unwrap(), [e]);
}
