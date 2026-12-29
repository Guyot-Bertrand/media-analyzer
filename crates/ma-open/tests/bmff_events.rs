//! Événements d'un MP4 (M8b, Tâche 13) : `emsg` (versions 0 et 1) d'un fMP4 et `emib`/`emeb`
//! d'une piste d'événements, relevés pendant l'indexation, placés sur les images par
//! l'alignement (unités de la pseudo-piste `EMSG_TRACK`, une par événement placé, puis
//! `Store::events_of_units`), jamais par comparaison d'instants bruts.

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_align::{FactsCache, FrameSpan, PeriodPicker};
use ma_core::{Codec, PtsOrder, TrackHorizon, TrackKind, TrackSegment, Unit, UnitKind};
use ma_io::{IoError, Locality, ReadAt, Source, SourceImpl};
use ma_open::{
    BmffReader, EMSG_TRACK, FsResolver, Input, Launch, Location, MediaFile, OpenError, OpenOptions,
    Registry,
};
use ma_store::{
    EventKind, EventRow, EventSource, ReadLane, Store, StoreOptions, TrackRow, Workspace,
};
use ma_store::{MessageFilter, PageFrom};
use ma_testkit::bmff::{
    BoxBuf, DefaultsIn, EditSpec, EmsgSpec, Layout, Mp4Spec, SampleEntrySpec, SampleSpec,
    TrackSpec, aac_esds, build, es_samples,
};
use ma_testkit::{annexb_units, corpus_file};

/// Délai de garde des attentes.
const WAIT: Duration = Duration::from_secs(60);

fn workspace() -> Arc<Workspace> {
    Arc::new(Workspace::temporary().unwrap())
}

fn store() -> Arc<Store> {
    workspace().create_store(StoreOptions::default()).unwrap()
}

/// Fin de l'indexation (au plus `WAIT`).
fn wait_end(m: &dyn MediaFile) -> Result<(), OpenError> {
    let t0 = Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            return end;
        }
        assert!(t0.elapsed() < WAIT, "indexation sans fin");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn indexed(path: &Path) -> Box<dyn MediaFile> {
    let m = Registry::mvp_opts(OpenOptions {
        syntax: Launch::WithIndex,
        ..OpenOptions::default()
    })
    .open(
        Location::File(path.to_path_buf()),
        Arc::new(FsResolver),
        &workspace(),
        StoreOptions::default(),
    )
    .unwrap();
    wait_end(&*m).unwrap();
    m.store().flush().unwrap();
    m
}

/// Fichier en mémoire, local.
#[derive(Debug)]
struct Mem(Vec<u8>);

impl ReadAt for Mem {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let from = (offset as usize).min(self.0.len());
        let n = buf.len().min(self.0.len() - from);
        buf[..n].copy_from_slice(&self.0[from..from + n]);
        Ok(n)
    }
}

impl SourceImpl for Mem {
    fn check_unchanged(&self) -> Result<(), IoError> {
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Local
    }
}

/// Ouvre et indexe `bytes` (MP4 en mémoire).
fn indexed_bytes(bytes: Vec<u8>) -> Box<dyn MediaFile> {
    let head = bytes[..bytes.len().min(64 << 10)].to_vec();
    let input = Input {
        location: Location::File("mem.mp4".into()),
        source: Source::Http(Arc::new(Mem(bytes)) as Arc<dyn SourceImpl>),
        head,
        resolver: Arc::new(FsResolver),
        workspace: None,
    };
    let m = BmffReader::default().open_media(input, store()).unwrap();
    wait_end(&m).unwrap();
    m.store().flush().unwrap();
    Box::new(m)
}

fn all_events(m: &dyn MediaFile) -> Vec<EventRow> {
    m.store().events(ReadLane::Query, 1, 10_000, None).unwrap()
}

fn video(m: &dyn MediaFile) -> u32 {
    m.videos().first().expect("une vidéo").id
}

/// `(pres_idx, PTS)` de toutes les images de `video`, par rang de présentation.
fn frames(m: &dyn MediaFile, video: u32) -> Vec<(u32, i64)> {
    let mut out: Vec<(u32, i64)> = (0..)
        .map_while(|d| m.frame_info(video, d).unwrap())
        .map(|f| (f.entry.pres_idx, f.entry.pts))
        .collect();
    out.sort_unstable();
    out
}

/// Événements des unités alignées `units` : ceux de la pseudo-piste par rang d'unité, les
/// autres par octet (comme `ma-engine`).
fn events_of(s: &Store, units: &[Unit]) -> Vec<EventRow> {
    let mp4: Vec<u64> = units
        .iter()
        .filter(|u| u.pid == EMSG_TRACK)
        .map(|u| u.seq)
        .collect();
    let other: Vec<(u32, u64)> = units
        .iter()
        .filter(|u| u.pid != EMSG_TRACK)
        .map(|u| (u.pid, u.offset))
        .collect();
    let mut out = s.events_of_units(ReadLane::Query, &mp4, 10_000).unwrap();
    out.extend(s.events_at(ReadLane::Query, &other).unwrap());
    out
}

/// Rangs (`seq`) des événements rendus pour l'image `pres_idx` : alignement puis unités.
fn events_on(m: &dyn MediaFile, video: u32, pres_idx: u32) -> Vec<u64> {
    let a = m.alignment(video, pres_idx).unwrap();
    let units: Vec<Unit> = a.tracks.iter().flat_map(|t| t.units.clone()).collect();
    events_of(m.store(), &units)
        .into_iter()
        .map(|e| e.seq)
        .collect()
}

/// Rang de présentation de l'image de l'événement `e` selon la vue Événements
/// (`MediaFile::frame_at_time`).
fn view_frame(m: &dyn MediaFile, video: u32, e: &EventRow) -> Option<u32> {
    let EventSource::Bytes { seg, .. } = e.source else {
        return None;
    };
    let d = m.frame_at_time(video, seg, e.pts?).unwrap()?;
    Some(m.frame_info(video, d).unwrap().unwrap().entry.pres_idx)
}

/// Messages d'identifiant `id`.
fn count(m: &dyn MediaFile, id: &str) -> usize {
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 10_000)
        .unwrap()
        .iter()
        .filter(|x| x.id == id)
        .count()
}

/// Image dont l'intervalle `[T, T + D)` contient `t` (D : écart à l'image suivante).
fn frame_of(frames: &[(u32, i64)], t: i64) -> Option<u32> {
    let k = frames.partition_point(|f| f.1 <= t);
    let (p, pts) = *frames.get(k.checked_sub(1)?)?;
    let next = frames.get(k).map(|f| f.1)?;
    (t >= pts && t < next).then_some(p)
}

#[ma_trace::covers("MP4.EVENT.01")]
#[test]
fn emsg_scte35_id3_listed_with_frame() {
    let m = indexed(&corpus_file("fmp4_emsg"));
    let ev = all_events(&*m);
    assert_eq!(ev.len(), 3, "{ev:#?}");
    let want = ma_testkit::manifest("fmp4_emsg").emsgs().to_vec();
    for (e, w) in ev.iter().zip(&want) {
        assert_eq!(e.kind, EventKind::Emsg);
        let EventSource::Bytes { track, seg, .. } = e.source else {
            panic!("événement d'octets attendu : {e:?}");
        };
        assert_eq!((track, seg), (EMSG_TRACK, 0));
        assert_eq!(e.scheme.as_deref(), Some(w.scheme.as_str()));
        assert_eq!(e.value.as_deref(), Some(w.value.as_str()));
        assert_eq!(e.id.as_deref(), Some(w.id.to_string().as_str()));
        assert_eq!(e.payload, w.data_bytes());
        assert_eq!(e.payload_len as usize, e.payload.len());
        assert_eq!(e.duration_s, Some(0.0));
        // Timescale de l'événement (MP4.EVENT.01).
        assert_eq!(e.timescale, Some(w.timescale));
    }
    // v1 SCTE-35 à 2,5 s sur la ligne de temps média de la vidéo : liste d'édition (1 024 / 12 800
    // s = 80 ms) appliquée, 2,42 s dans l'horloge commune. v0 ID3 : 0,2 s après le début du
    // fragment 3 (3 s).
    assert_eq!(ev[0].pts, Some(217_800));
    assert_eq!(ev[0].time_s, Some(2.42));
    assert_eq!(ev[1].pts, Some(288_000));
    assert_eq!(ev[1].time_s, Some(3.2));
    assert!(ev[0].placed && ev[1].placed);
    let v = video(&*m);
    let fr = frames(&*m, v);
    for e in &ev[..2] {
        let p = frame_of(&fr, e.pts.unwrap()).expect("image de l'instant");
        assert!(events_on(&*m, v, p).contains(&e.seq), "{e:?} sur {p}");
        assert_eq!(view_frame(&*m, v, e), Some(p));
        for q in [p - 1, p + 1] {
            assert!(
                !events_on(&*m, v, q).contains(&e.seq),
                "{e:?} aussi sur {q}"
            );
        }
    }
    // Image 60 (2,40 s) pour le SCTE-35 : 62 sans la liste d'édition.
    assert_eq!(frame_of(&fr, 217_800), Some(60));
}

/// fMP4 de `es_h264` (90 kHz, 25 images par fragment), liste d'édition `media_time` = PTS de
/// la 1re image, et deux `emsg` devant le fragment 1 : v0 à 0,2 s de son début, v1 au même
/// instant en temps absolu de la ligne de temps média.
fn v0_v1_file() -> Vec<u8> {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let mut short = Vec::new();
    for (_, u) in annexb_units(&es, true) {
        short.extend([0, 0, 0, 1]);
        short.extend(&u[..u.len().min(200)]);
    }
    let (config, samples) = es_samples(&short, Codec::H264, 4, 3600);
    let first = i64::from(samples[0].cts);
    let earliest = (25..50)
        .map(|k| i64::try_from(k).unwrap() * 3600 + i64::from(samples[k].cts))
        .min()
        .unwrap();
    assert_eq!(earliest - first, 90_000, "fragment 1 à 1 s");
    let emsg = |version: u8, timescale: u32, time: u64| EmsgSpec {
        version,
        scheme: "urn:test".to_owned(),
        value: "v".to_owned(),
        timescale,
        time,
        duration: 0xFFFF_FFFF,
        id: u32::from(version) + 7,
        data: vec![version; 3],
        before_fragment: 1,
    };
    build(&Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Avc {
                config,
                width: 1280,
                height: 720,
            }],
            samples,
            edits: vec![EditSpec {
                duration: 0,
                media_time: first,
                rate: 0x0001_0000,
            }],
            length_size: 4,
        }],
        layout: Layout::Fragmented {
            samples_per_fragment: 25,
            sidx: false,
            styp: None,
            tfdt: true,
            one_track_per_fragment: false,
            defaults_in: DefaultsIn::Trun,
        },
        co64: false,
        stz2: false,
        emsg: vec![
            emsg(0, 1000, 200),
            emsg(1, 90_000, u64::try_from(earliest + 18_000).unwrap()),
        ],
        pssh: Vec::new(),
    })
}

#[ma_trace::covers("MP4.EVENT.01")]
#[test]
fn emsg_v0_relative_v1_absolute() {
    let m = indexed_bytes(v0_v1_file());
    let ev = all_events(&*m);
    assert_eq!(ev.len(), 2, "{ev:#?}");
    for e in &ev {
        assert_eq!(e.pts, Some(108_000), "{e:?}");
        assert!(e.placed);
        // `event_duration` 0xFFFFFFFF : durée inconnue.
        assert_eq!(e.duration_s, None);
    }
    let v = video(&*m);
    let p = frame_of(&frames(&*m, v), 108_000).unwrap();
    assert_eq!(p, 30);
    let on = events_on(&*m, v, p);
    assert!(ev.iter().all(|e| on.contains(&e.seq)), "{on:?}");
}

#[ma_trace::covers("MP4.EVENT.01")]
#[test]
fn emsg_outside_variant_unplaced() {
    let m = indexed(&corpus_file("fmp4_emsg"));
    let ev = all_events(&*m);
    let out = &ev[2];
    assert_eq!(out.kind, EventKind::Emsg);
    assert_eq!(out.id.as_deref(), Some("3"));
    // 60 s − 80 ms : hors des 10 s du fichier.
    assert_eq!(out.pts, Some(5_392_800));
    assert!(!out.placed);
    let v = video(&*m);
    for (p, _) in frames(&*m, v) {
        assert!(!events_on(&*m, v, p).contains(&out.seq), "sur l'image {p}");
    }
}

#[ma_trace::covers("MP4.EVENT.02")]
#[test]
fn emib_one_event_per_sample_emeb_none() {
    let m = indexed(&corpus_file("fmp4_evte"));
    let mut ev = all_events(&*m);
    assert_eq!(ev.len(), 5, "{ev:#?}");
    // Écrits à mesure qu'ils sont tranchés : rangés ici par échantillon.
    ev.sort_by_key(|e| match e.source {
        EventSource::Bytes { offset, .. } => offset,
        EventSource::ManifestLine { .. } | EventSource::DashEvent { .. } => u64::MAX,
    });
    let units = m.store().units(2, 0..100).unwrap();
    assert_eq!(units.len(), 10);
    for (k, e) in ev.iter().enumerate() {
        assert_eq!(e.kind, EventKind::Emib);
        let u = &units[2 * k];
        assert_eq!(
            e.source,
            EventSource::Bytes {
                offset: u.offset,
                track: 2,
                seg: 0
            }
        );
        // `presentation_time_delta` nul : l'instant de l'échantillon.
        assert_eq!(e.pts, u.time);
        assert_eq!(e.id.as_deref(), Some((k + 1).to_string().as_str()));
        assert_eq!(e.scheme.as_deref(), Some("urn:scte:scte35:2013:bin"));
        assert_eq!(e.duration_s, Some(1.0));
        assert_eq!(e.payload.len(), 20);
        assert!(e.timescale.is_some_and(|t| t > 0));
    }
    // Aucun événement pour les `emeb`.
    for u in units.iter().skip(1).step_by(2) {
        let at = m
            .store()
            .events_at(ReadLane::Query, &[(2, u.offset)])
            .unwrap();
        assert!(at.is_empty(), "{at:?}");
    }
    // Un `emib` placé est rendu par l'image qui porte son instant.
    let v = video(&*m);
    let fr = frames(&*m, v);
    let placed: Vec<&EventRow> = ev.iter().filter(|e| e.placed).collect();
    assert_ne!(placed.len(), 0);
    for e in placed {
        let p = frame_of(&fr, e.pts.unwrap()).unwrap();
        assert!(events_on(&*m, v, p).contains(&e.seq));
        assert_eq!(view_frame(&*m, v, e), Some(p));
    }
}

fn emib(delta: i64, id: u32) -> Vec<u8> {
    let mut b = BoxBuf::full(*b"emib", 0, 0);
    b.u32(0).i64(delta).u32(1000).u32(id);
    b.bytes(b"urn:test\0v\0").bytes(&[1, 2, 3]);
    b.finish()
}

/// Entrée hostile : piste d'événements (seule, sans vidéo) dont un échantillon est illisible,
/// un autre porte plus de `max_side_boxes` boîtes, un `emib` à `presentation_time_delta`
/// extrême ; aucun ne fait échouer l'indexation, chaque coupe est signalée une fois (avertissement).
#[ma_trace::covers("MP4.EVENT.02")]
#[test]
fn event_track_hostile_samples_warned() {
    let sample = |data: Vec<u8>| SampleSpec {
        data,
        duration: 1000,
        cts: 0,
        sync: true,
        entry: 1,
    };
    let many: Vec<u8> = (0..1100).flat_map(|k| emib(0, k)).collect();
    let bytes = build(&Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 7,
            handler: *b"meta",
            timescale: 1000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Evte],
            samples: vec![
                sample(b"garbage!".to_vec()),
                sample(emib(0, 1)),
                sample(b"\0\0\0\x08xxxx".to_vec()),
                sample(many),
                sample(emib(i64::MIN, 2)),
                sample(Vec::new()),
            ],
            edits: Vec::new(),
            length_size: 0,
        }],
        layout: Layout::Fragmented {
            samples_per_fragment: 2,
            sidx: false,
            styp: None,
            tfdt: true,
            one_track_per_fragment: false,
            defaults_in: DefaultsIn::Trun,
        },
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    });
    let m = indexed_bytes(bytes);
    let ev = all_events(&*m);
    // 1 + 1 024 (boîtes coupées à la limite) + 1.
    assert_eq!(ev.len(), 1026);
    assert!(ev.iter().all(|e| e.kind == EventKind::Emib && !e.placed));
    assert_eq!(ev[0].id.as_deref(), Some("1"));
    assert_eq!(ev[1025].id.as_deref(), Some("2"));
    assert_eq!(ev[1025].pts, Some(i64::MIN + 360_000));
    let msgs = m
        .store()
        .messages(&MessageFilter::default(), PageFrom::Start, 10_000)
        .unwrap();
    let count = |id: &str| msgs.iter().filter(|x| x.id == id).count();
    assert_eq!(count("mp4-event-sample-invalid"), 1, "{msgs:#?}");
    assert_eq!(count("mp4-events-unsettled"), 0, "{msgs:#?}");
    let limit: Vec<_> = msgs.iter().filter(|x| x.id == "mp4-count-limit").collect();
    assert_eq!(limit.len(), 1, "{msgs:#?}");
    assert!(
        msgs.iter()
            .filter(|x| x.id.starts_with("mp4-event"))
            .chain(limit)
            .all(|x| x.severity == ma_core::Severity::Warning)
    );
}

/// Base écrite à la main : vidéo fictive (périodes 0 et 1), pseudo-piste `EMSG_TRACK` avec une
/// unité et un événement par période **au même instant brut** ; l'image d'une période ne rend
/// que l'événement de la sienne (F13 ; le cas de bout en bout est à la Tâche 15).
#[test]
fn events_never_cross_period() {
    let s = store();
    s.put_tracks(vec![TrackRow {
        pid: EMSG_TRACK,
        program: 0,
        stream_type: 0,
        kind: TrackKind::Data,
        unit: UnitKind::Pes,
    }])
    .unwrap();
    let t = 90_000i64;
    let unit = |seq: u64, offset: u64, period: u32| Unit {
        pid: EMSG_TRACK,
        seq,
        offset,
        size: 40,
        kind: UnitKind::Pes,
        time_kind: ma_core::TimeKind::Pts,
        pts33: None,
        raw_time: Some(t),
        samples: None,
        duration: None,
        time: Some(t),
        seg: Some(period),
        seg_hint: period,
        damaged: false,
    };
    let seg = |period: u32, offset: u64| TrackSegment {
        pid: EMSG_TRACK,
        seg: period,
        anchor_raw33: 0,
        anchor: t,
        lo: t,
        hi: t,
        first_offset: offset,
        end_offset: None,
    };
    let event = |offset: u64, period: u32| EventRow {
        seq: 0,
        kind: EventKind::Emsg,
        source: EventSource::Bytes {
            offset,
            track: EMSG_TRACK,
            seg: period,
        },
        segment: None,
        pts: Some(t),
        time_s: Some(1.0),
        duration_s: None,
        scheme: Some("urn:test".to_owned()),
        value: None,
        id: Some(period.to_string()),
        payload: Vec::new(),
        payload_len: 0,
        placed: true,
        timescale: Some(1000),
        unit: Some(u64::from(period)),
    };
    s.put_units_with_events(
        vec![unit(0, 100, 0), unit(1, 5000, 1)],
        vec![seg(0, 100), seg(1, 5000)],
        vec![(
            EMSG_TRACK,
            TrackHorizon {
                seg: 1,
                time: i64::MAX,
                offset: u64::MAX,
            },
        )],
        vec![event(100, 0), event(5000, 1)],
    )
    .unwrap();
    s.flush().unwrap();
    let tracks = s.tracks().unwrap();
    let cache = FactsCache::default();
    for period in [0u32, 1] {
        let frame = FrameSpan {
            video: 1,
            pres_idx: period,
            order: PtsOrder::Presentation,
            time: t - 1800,
            duration: 3600,
            seg: period,
            offset: 0,
            captions: false,
            start_lost: None,
        };
        let a = ma_align::align(&s, &frame, &tracks, &PeriodPicker, &cache, true).unwrap();
        let units: Vec<Unit> = a.tracks.iter().flat_map(|t| t.units.clone()).collect();
        let ev = events_of(&s, &units);
        assert_eq!(ev.len(), 1, "période {period} : {ev:?}");
        assert_eq!(ev[0].id.as_deref(), Some(period.to_string().as_str()));
    }
}

/// Piste vidéo de `es_h264` (90 kHz, 3 600 par image), liste d'édition `media_time` = PTS de la
/// 1re image (présentation à 0) ; nombre d'images.
fn h264_track() -> (TrackSpec, usize) {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let mut short = Vec::new();
    for (_, u) in annexb_units(&es, true) {
        short.extend([0, 0, 0, 1]);
        short.extend(&u[..u.len().min(200)]);
    }
    let (config, samples) = es_samples(&short, Codec::H264, 4, 3600);
    let first = i64::from(samples[0].cts);
    let n = samples.len();
    let track = TrackSpec {
        track_id: 1,
        handler: *b"vide",
        timescale: 90_000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Avc {
            config,
            width: 1280,
            height: 720,
        }],
        samples,
        edits: vec![EditSpec {
            duration: 0,
            media_time: first,
            rate: 0x0001_0000,
        }],
        length_size: 4,
    };
    (track, n)
}

fn fragmented(tracks: Vec<TrackSpec>, per_fragment: u32, emsg: Vec<EmsgSpec>) -> Vec<u8> {
    build(&Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6"])),
        movie_timescale: 1000,
        tracks,
        layout: Layout::Fragmented {
            samples_per_fragment: per_fragment,
            sidx: false,
            styp: None,
            tfdt: true,
            one_track_per_fragment: false,
            defaults_in: DefaultsIn::Trun,
        },
        co64: false,
        stz2: false,
        emsg,
        pssh: Vec::new(),
    })
}

fn emsg_spec(version: u8, timescale: u32, time: u64, id: u32, before_fragment: u32) -> EmsgSpec {
    EmsgSpec {
        version,
        scheme: "urn:test".to_owned(),
        value: "v".to_owned(),
        timescale,
        time,
        duration: 0,
        id,
        data: vec![1, 2, 3],
        before_fragment,
    }
}

/// `emib` à `presentation_time_delta` positif, négatif, et hors du fichier dans les deux sens
/// (piste `evte` à 90 kHz, échantillons de 1 s) : une seule règle de placement (échantillon +
/// delta) pour la liste d'une image et la vue Événements ; un `emib` non placé n'est sur aucune
/// image.
#[ma_trace::covers("MP4.EVENT.02")]
#[test]
fn emib_delta_one_placement() {
    let (vt, n) = h264_track();
    assert!(n >= 30, "{n} images");
    let sample = |data: Vec<u8>| SampleSpec {
        data,
        duration: 90_000,
        cts: 0,
        sync: true,
        entry: 1,
    };
    let mut s0 = emib(45_000, 1);
    s0.extend(emib(-900_000, 2));
    let mut s1 = emib(-9_000, 3);
    s1.extend(emib(1 << 40, 4));
    let evte = TrackSpec {
        track_id: 2,
        handler: *b"meta",
        timescale: 90_000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Evte],
        samples: vec![sample(s0), sample(s1)],
        edits: Vec::new(),
        length_size: 0,
    };
    let m = indexed_bytes(fragmented(vec![vt, evte], 25, Vec::new()));
    let mut ev = all_events(&*m);
    assert_eq!(ev.len(), 4, "{ev:#?}");
    ev.sort_by_key(|e| e.id.clone());
    let pts: Vec<Option<i64>> = ev.iter().map(|e| e.pts).collect();
    assert_eq!(
        pts,
        [
            Some(45_000),
            Some(-900_000),
            Some(81_000),
            Some(90_000 + (1 << 40))
        ]
    );
    assert_eq!(
        ev.iter().map(|e| e.placed).collect::<Vec<_>>(),
        [true, false, true, false]
    );
    assert!(ev.iter().all(|e| e.timescale == Some(90_000)));
    let v = video(&*m);
    let fr = frames(&*m, v);
    // 0,5 s ⇒ image 12 ; 0,9 s ⇒ image 22.
    for (e, want) in [(&ev[0], 12), (&ev[2], 22)] {
        let p = frame_of(&fr, e.pts.unwrap()).unwrap();
        assert_eq!(p, want);
        assert_eq!(view_frame(&*m, v, e), Some(p));
        let on: Vec<u32> = fr
            .iter()
            .map(|f| f.0)
            .filter(|&q| events_on(&*m, v, q).contains(&e.seq))
            .collect();
        assert_eq!(on, [p], "{e:?}");
    }
    for e in [&ev[1], &ev[3]] {
        assert_eq!(view_frame(&*m, v, e), None);
        for (q, _) in &fr {
            assert!(!events_on(&*m, v, *q).contains(&e.seq), "{e:?} sur {q}");
        }
    }
    assert_eq!(count(&*m, "mp4-events-unsettled"), 0);
}

/// Audio seul et `emsg` (plus que la borne d'attente de 4 096) : tous écrits, non placés, sans
/// attente ni avertissement.
#[ma_trace::covers("MP4.EVENT.01")]
#[test]
fn audio_only_emsg_written_unplaced() {
    let audio = TrackSpec {
        track_id: 1,
        handler: *b"soun",
        timescale: 48_000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Mp4a {
            esds: aac_esds(&[0x11, 0x90]),
            rate: 48_000,
            channels: 2,
            qt_version: 0,
        }],
        samples: vec![
            SampleSpec {
                data: vec![0; 16],
                duration: 1920,
                cts: 0,
                sync: true,
                entry: 1,
            };
            50
        ],
        edits: Vec::new(),
        length_size: 0,
    };
    // 100 par fragment (au plus 1 024 boîtes de côté par fragment).
    let emsg: Vec<EmsgSpec> = (0..5000)
        .map(|k| emsg_spec(1, 1000, u64::from(k), k, k / 100))
        .collect();
    let m = indexed_bytes(fragmented(vec![audio], 1, emsg));
    let ev = all_events(&*m);
    assert_eq!(ev.len(), 5000);
    assert!(ev.iter().all(|e| !e.placed && e.kind == EventKind::Emsg));
    assert_eq!(count(&*m, "mp4-events-unsettled"), 0);
    // Sans événement placé, pas de pseudo-piste.
    assert!(
        m.store()
            .tracks()
            .unwrap()
            .iter()
            .all(|t| t.pid != EMSG_TRACK)
    );
}

/// Un `emsg` après la fin du fichier, suivi de plus de 4 096 `emsg` couverts : il n'en retient
/// aucun (pas d'avertissement), il est écrit non placé à la fin ; les autres sont placés.
#[ma_trace::covers("MP4.EVENT.01")]
#[test]
fn event_after_end_blocks_nothing() {
    let (vt, n) = h264_track();
    assert!(n >= 30, "{n} images");
    // Devant les fragments 2 à 6 (5 images chacun ; au plus 1 024 boîtes de côté par
    // fragment), 1 000 par fragment : les 10 premières images sont traitées ; v1 sur la ligne de
    // temps média (liste d'édition) : `media_time` + 0,2 s (image 5).
    let first = match &vt.edits[..] {
        [e] => u64::try_from(e.media_time).unwrap(),
        _ => unreachable!(),
    };
    let mut emsg = vec![emsg_spec(1, 90_000, first + 3_600_000, 0, 2)];
    emsg.extend((1..=5000).map(|k| emsg_spec(1, 90_000, first + 18_000, k, 2 + (k - 1) / 1000)));
    let m = indexed_bytes(fragmented(vec![vt], 5, emsg));
    let ev = all_events(&*m);
    assert_eq!(ev.len(), 5001);
    let late: Vec<&EventRow> = ev.iter().filter(|e| e.id.as_deref() == Some("0")).collect();
    assert_eq!(late.len(), 1);
    assert!(!late[0].placed);
    assert_eq!(late[0].pts, Some(3_600_000));
    // Écrit en dernier (fin de l'indexation), les autres sans l'attendre.
    assert_eq!(ev.last().unwrap().id.as_deref(), Some("0"));
    assert!(
        ev.iter()
            .filter(|e| e.id.as_deref() != Some("0"))
            .all(|e| e.placed)
    );
    assert_eq!(count(&*m, "mp4-events-unsettled"), 0);
    let v = video(&*m);
    // L'alignement rend au plus `MAX_TRACK_UNITS` unités par piste.
    assert_eq!(events_on(&*m, v, 5).len(), ma_align::MAX_TRACK_UNITS);
}
