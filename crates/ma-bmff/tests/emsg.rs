//! Boîtes `emsg` (versions 0 et 1) devant les fragments et échantillons d'événements
//! (`emib`/`emeb`, ISO/IEC 23001-18) d'une piste `evte` : corpus (`fmp4_emsg`, `fmp4_evte`) et
//! fichiers construits par `ma_testkit::bmff`.
#![allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]

use std::sync::atomic::AtomicBool;

use ma_bmff::{
    Emsg, EmsgTime, EventSample, Fragment, FragmentReader, Limits, Movie, ReadError,
    parse_event_sample, parse_movie, read_tree,
};
use ma_testkit::bmff::{
    BoxBuf, DefaultsIn, EmsgSpec, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, build,
};
use ma_testkit::{corpus_file, manifest};
use ma_trace::covers;

fn movie(bytes: &[u8]) -> Movie {
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let tree = read_tree(&bytes, 0..bytes.len() as u64, &limits, &cancel).unwrap();
    parse_movie(&bytes, &tree, &limits, &cancel).unwrap()
}

fn read_all(bytes: &[u8]) -> Vec<Fragment> {
    let m = movie(bytes);
    let mut r = FragmentReader::new(Some(&m));
    let mut at = 0;
    let mut out = Vec::new();
    while let Some(f) = r
        .next(
            &bytes,
            at,
            bytes.len() as u64,
            &Limits::default(),
            &AtomicBool::new(false),
        )
        .unwrap()
    {
        at = f.range.end;
        out.push(f);
    }
    out
}

fn spec(emsg: Vec<EmsgSpec>) -> Mp4Spec {
    Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 1000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Avc {
                config: vec![1, 0x64, 0, 0x1F, 0xFF, 0xE0, 0],
                width: 320,
                height: 240,
            }],
            samples: (0..6)
                .map(|k| SampleSpec {
                    data: vec![k; 10],
                    duration: 40,
                    cts: 0,
                    sync: true,
                    entry: 1,
                })
                .collect(),
            edits: Vec::new(),
            length_size: 4,
        }],
        layout: Layout::Fragmented {
            samples_per_fragment: 2,
            sidx: true,
            styp: Some(vec![*b"msdh"]),
            tfdt: true,
            one_track_per_fragment: false,
            defaults_in: DefaultsIn::Trun,
        },
        co64: false,
        stz2: false,
        emsg,
        pssh: Vec::new(),
    }
}

#[test]
#[covers("MP4.EVENT.01")]
fn emsg_v0_v1_fields() {
    let big: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
    let bytes = build(&spec(vec![
        EmsgSpec {
            version: 0,
            scheme: "https://aomedia.org/emsg/ID3".into(),
            value: "v".into(),
            timescale: 1000,
            time: 200,
            duration: 30,
            id: 7,
            data: b"ID3\x04".to_vec(),
            before_fragment: 1,
        },
        EmsgSpec {
            version: 1,
            scheme: "urn:scte:scte35:2013:bin".into(),
            value: String::new(),
            timescale: 90_000,
            time: 0x1_0000_0001,
            duration: 0xFFFF_FFFF,
            id: 8,
            data: big.clone(),
            before_fragment: 2,
        },
    ]));
    let frags = read_all(&bytes);
    assert_eq!(frags.len(), 3);
    assert!(frags[0].emsg.is_empty());
    let [a] = frags[1].emsg.as_slice() else {
        panic!("{:?}", frags[1].emsg)
    };
    let [b] = frags[2].emsg.as_slice() else {
        panic!("{:?}", frags[2].emsg)
    };
    // Devant le `moof`, après `styp` et `sidx` : dans la plage du fragment.
    assert!(frags[1].range.start < a.offset && a.offset < frags[1].moof_offset);
    assert_eq!(
        (a.version, a.scheme.as_str(), a.value.as_str()),
        (0, "https://aomedia.org/emsg/ID3", "v")
    );
    assert_eq!(
        (a.timescale, a.time, a.duration, a.id),
        (1000, EmsgTime::Delta(200), 30, 7)
    );
    assert_eq!((a.data.as_slice(), a.data_len), (&b"ID3\x04"[..], 4));
    assert_eq!(
        (b.version, b.scheme.as_str(), b.value.as_str()),
        (1, "urn:scte:scte35:2013:bin", "")
    );
    assert_eq!(
        (b.timescale, b.time, b.duration, b.id),
        (90_000, EmsgTime::Absolute(0x1_0000_0001), 0xFFFF_FFFF, 8)
    );
    // Données gardées : 4 096 octets ; longueur d'origine.
    assert_eq!(b.data, big[..4096]);
    assert_eq!(b.data_len, 5000);
    assert!(frags.iter().all(|f| f.findings.is_empty()));
}

#[test]
#[covers("MP4.EVENT.01")]
fn corpus_emsg_match_manifest() {
    let bytes = std::fs::read(corpus_file("fmp4_emsg")).unwrap();
    let frags = read_all(&bytes);
    let got: Vec<(u32, &Emsg)> = frags
        .iter()
        .flat_map(|f| f.emsg.iter().map(move |e| (f.index, e)))
        .collect();
    let want = manifest("fmp4_emsg").emsgs().to_vec();
    assert_eq!(got.len(), want.len());
    for ((index, e), w) in got.iter().zip(&want) {
        assert_eq!(Some(*index), w.fragment);
        assert_eq!(e.version, w.version);
        assert_eq!(
            (e.scheme.as_str(), e.value.as_str()),
            (&*w.scheme, &*w.value)
        );
        assert_eq!(
            (e.timescale, e.duration, e.id),
            (w.timescale, w.duration, w.id)
        );
        let time = match e.time {
            EmsgTime::Delta(d) => u64::from(d),
            EmsgTime::Absolute(t) => t,
        };
        assert_eq!(time, w.time);
        assert_eq!(e.data, w.data_bytes());
        assert_eq!(e.data_len as usize, w.data_bytes().len());
    }
}

#[test]
#[covers("MP4.EVENT.02")]
fn event_samples_emib_emeb() {
    let bytes = std::fs::read(corpus_file("fmp4_evte")).unwrap();
    let m = movie(&bytes);
    let evte = m.tracks.iter().find(|t| &t.handler == b"meta").unwrap();
    assert_eq!(&evte.entries[0].format, b"evte");
    let frags = read_all(&bytes);
    // Piste d'événements entière dans le 1er fragment.
    let samples: Vec<_> = frags
        .iter()
        .flat_map(|f| &f.trafs)
        .filter(|t| t.track_id == evte.track_id)
        .flat_map(|t| &t.samples)
        .collect();
    assert_eq!(samples.len(), 10);
    assert!(
        frags[0]
            .trafs
            .iter()
            .any(|t| t.track_id == evte.track_id && t.samples.len() == 10)
    );
    for (k, s) in samples.iter().enumerate() {
        assert_eq!((s.dts, s.duration), (k as u64 * 1000, 1000));
        let at = s.offset as usize;
        let ev = parse_event_sample(&bytes[at..at + s.size as usize], &Limits::default()).unwrap();
        assert!(!ev.truncated);
        let [ev] = ev.events.as_slice() else {
            panic!("une boîte par échantillon : {ev:?}")
        };
        if k % 2 == 0 {
            let EventSample::Emib(e) = ev else {
                panic!("emib attendu : {ev:?}")
            };
            assert_eq!(e.presentation_time_delta, 0);
            assert_eq!((e.duration, e.id), (1000, k as u32 / 2 + 1));
            assert_eq!(
                (e.scheme.as_str(), e.value.as_str()),
                ("urn:scte:scte35:2013:bin", "")
            );
            assert_eq!(e.data[0], 0xFC);
            assert_eq!(e.data.len(), 20);
        } else {
            assert_eq!(*ev, EventSample::Emeb);
        }
    }
}

fn emib(delta: i64, id: u32, scheme: &str, data: &[u8]) -> Vec<u8> {
    let mut b = BoxBuf::full(*b"emib", 0, 0);
    b.u32(0).i64(delta).u32(3).u32(id);
    b.bytes(scheme.as_bytes()).u8(0).bytes(b"v\0").bytes(data);
    b.finish()
}

#[test]
#[covers("MP4.EVENT.02")]
fn event_sample_several_emib() {
    let limits = Limits::default();
    // Deux événements actifs en même temps (SCTE-35 et ID3) dans un échantillon.
    let mut both = emib(0, 1, "urn:scte:scte35:2013:bin", &[0xFC]);
    both.extend(emib(-2, 2, "https://aomedia.org/emsg/ID3", b"ID3"));
    let got = parse_event_sample(&both, &limits).unwrap();
    assert!(!got.truncated);
    let ids: Vec<(u32, i64, &str)> = got
        .events
        .iter()
        .map(|e| match e {
            EventSample::Emib(e) => (e.id, e.presentation_time_delta, e.scheme.as_str()),
            EventSample::Emeb => panic!("emib attendu"),
        })
        .collect();
    assert_eq!(
        ids,
        [
            (1, 0, "urn:scte:scte35:2013:bin"),
            (2, -2, "https://aomedia.org/emsg/ID3")
        ]
    );
    // `emeb` seule.
    let empty = parse_event_sample(&BoxBuf::new(*b"emeb").finish(), &limits).unwrap();
    assert_eq!(empty.events, [EventSample::Emeb]);
    // Borne : `max_side_boxes` boîtes, coupe marquée.
    let low = Limits {
        max_side_boxes: 1,
        ..Limits::default()
    };
    let cut = parse_event_sample(&both, &low).unwrap();
    assert_eq!((cut.events.len(), cut.truncated), (1, true));
    // Une 2e boîte fautive fait refuser l'échantillon.
    let mut bad = emib(0, 1, "s", &[]);
    bad.extend([0, 0, 0, 9, b'f', b'r', b'e', b'e', 0]);
    assert_eq!(parse_event_sample(&bad, &limits), Err(ReadError::Invalid));
}

#[test]
fn event_sample_faults() {
    let limits = Limits::default();
    let ok = emib(-5, 4, "s", &[9, 9]);
    let got = parse_event_sample(&ok, &limits).unwrap();
    let [EventSample::Emib(e)] = got.events.as_slice() else {
        panic!()
    };
    assert_eq!((e.presentation_time_delta, e.duration, e.id), (-5, 3, 4));
    assert_eq!(
        (e.scheme.as_str(), e.value.as_str(), e.data.as_slice()),
        ("s", "v", &[9u8, 9][..])
    );
    // Coupé, vide, d'un autre type, taille hors de l'échantillon : refusé sans panique.
    for bad in [
        &ok[..20],
        &[][..],
        &BoxBuf::new(*b"free").finish()[..],
        &[0, 0, 0, 200, b'e', b'm', b'e', b'b'][..],
        &[0, 0, 0, 1, b'e', b'm', b'e', b'b'][..],
    ] {
        assert!(
            matches!(
                parse_event_sample(bad, &limits),
                Err(ReadError::Eof | ReadError::Invalid)
            ),
            "{bad:?}"
        );
    }
    // Chaînes sans terminateur : refusé.
    let mut b = BoxBuf::full(*b"emib", 0, 0);
    b.u32(0).i64(0).u32(0).u32(0).bytes(b"abc");
    assert!(parse_event_sample(&b.finish(), &limits).is_err());
}

#[test]
fn emsg_after_last_fragment_is_kept() {
    // `emsg` en fin de fichier, après le dernier `mdat` : rendu « après le dernier fragment ».
    let mut bytes = build(&spec(Vec::new()));
    let tail = bytes.len() as u64;
    bytes.extend(ma_testkit::bmff::emsg_box(&EmsgSpec {
        version: 1,
        scheme: "urn:scte:scte35:2013:bin".into(),
        value: String::new(),
        timescale: 90_000,
        time: 9,
        duration: 0,
        id: 5,
        data: vec![0xFC],
        before_fragment: 0,
    }));
    let m = movie(&bytes);
    let mut r = FragmentReader::new(Some(&m));
    let cancel = AtomicBool::new(false);
    let limits = Limits::default();
    let mut at = 0;
    let mut n = 0;
    while let Some(f) = r
        .next(&bytes, at, bytes.len() as u64, &limits, &cancel)
        .unwrap()
    {
        at = f.range.end;
        n += 1;
    }
    assert_eq!((n, at), (3, tail));
    let t = r.take_trailing().unwrap();
    assert_eq!(t.range, tail..bytes.len() as u64);
    assert_eq!(t.emsg.len(), 1);
    assert_eq!((t.emsg[0].offset, t.emsg[0].id), (tail, 5));
    assert!(r.take_trailing().is_none());
    // Sans boîte en trop : rien.
    let clean = build(&spec(Vec::new()));
    let mut r = FragmentReader::new(Some(&m));
    let mut at = 0;
    while let Some(f) = r
        .next(&clean, at, clean.len() as u64, &limits, &cancel)
        .unwrap()
    {
        at = f.range.end;
    }
    assert!(r.take_trailing().is_none());
}
