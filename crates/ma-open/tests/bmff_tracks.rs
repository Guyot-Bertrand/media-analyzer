//! Fichiers MP4/MOV (M8b, Tâche 9) : pistes autres que la vidéo (audio, sous-titres, données),
//! leurs unités tirées des tables, instant brut signé (`raw_time`), alignement par période
//! contre un calcul exact (rationnels, liste d'édition), `track_ID` sur 32 bits de bout en bout,
//! fichier audio seul.

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation)]
// Instants exacts affichés en ticks (`f64`) dans les messages et arrondis pour une comparaison :
// valeurs de quelques millions, exactes en `f64`.
#![allow(clippy::cast_precision_loss)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_core::{AlignStatus, AudioCodec, Codec, TrackKind, Unit, UnitKind};
use ma_open::{
    FsResolver, Launch, Location, MediaFile, OpenError, OpenOptions, OpenStatus, Opener, Registry,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, StoredMessage, TrackRow, Workspace};
use ma_testkit::bmff::{
    EditSpec, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, aac_esds, build, es_samples,
};
use ma_testkit::{corpus_file, ffprobe_stream_packets};

/// Délai de garde des attentes.
const WAIT: Duration = Duration::from_secs(60);

fn workspace() -> Arc<Workspace> {
    Arc::new(Workspace::temporary().unwrap())
}

fn registry() -> Registry {
    Registry::mvp_opts(OpenOptions {
        syntax: Launch::WithIndex,
        ..OpenOptions::default()
    })
}

fn open_file(path: &Path) -> Box<dyn MediaFile> {
    registry()
        .open(
            Location::File(path.to_path_buf()),
            Arc::new(FsResolver),
            &workspace(),
            StoreOptions::default(),
        )
        .unwrap()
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
    let m = open_file(path);
    wait_end(&*m).unwrap();
    m.store().flush().unwrap();
    m
}

fn messages(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
}

fn with_id<'a>(msgs: &'a [StoredMessage], id: &str) -> Vec<&'a StoredMessage> {
    msgs.iter().filter(|m| m.id == id).collect()
}

fn tracks(m: &dyn MediaFile) -> Vec<TrackRow> {
    m.store().tracks().unwrap()
}

fn units(m: &dyn MediaFile, pid: u32) -> Vec<Unit> {
    m.store().units(pid, 0..u64::MAX).unwrap()
}

/// MP4 construit écrit dans `dir` et indexé en entier.
fn open_built(bytes: &[u8], dir: &Path, name: &str) -> Box<dyn MediaFile> {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    indexed(&path)
}

fn spec(tracks: Vec<TrackSpec>) -> Mp4Spec {
    Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks,
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    }
}

/// Piste vidéo `es_h264` (90 kHz, 3 600 par image), `track_ID` `id`, liste d'édition `edits`.
fn video_track(id: u32, edits: Vec<EditSpec>) -> TrackSpec {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    TrackSpec {
        track_id: id,
        handler: *b"vide",
        timescale: 90_000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Avc {
            config,
            width: 1280,
            height: 720,
        }],
        samples,
        edits,
        length_size: 4,
    }
}

/// Piste AAC (48 kHz, 1 024 par trame), `n` trames de 16 octets.
fn aac_track(id: u32, n: usize, edits: Vec<EditSpec>) -> TrackSpec {
    TrackSpec {
        track_id: id,
        handler: *b"soun",
        timescale: 48_000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Mp4a {
            esds: aac_esds(&[0x11, 0x90]),
            rate: 48_000,
            channels: 2,
            qt_version: 0,
        }],
        samples: (0..n)
            .map(|i| SampleSpec {
                data: vec![i as u8; 16],
                duration: 1024,
                cts: 0,
                sync: true,
                entry: 1,
            })
            .collect(),
        edits,
        length_size: 0,
    }
}

fn edit(media_time: i64) -> Vec<EditSpec> {
    vec![EditSpec {
        duration: 0,
        media_time,
        rate: 0x0001_0000,
    }]
}

// ------------------------------------------------------------------ calcul exact

/// Instant exact en secondes : `num / den`.
#[derive(Debug, Clone, Copy)]
struct Exact {
    num: i128,
    den: i128,
}

impl Exact {
    /// `a − b` en secondes, multiplié par `a.den·b.den` (signe de la comparaison).
    fn cmp_num(a: Exact, b: Exact) -> i128 {
        a.num * b.den - b.num * a.den
    }

    fn lt(a: Exact, b: Exact) -> bool {
        Exact::cmp_num(a, b) < 0
    }

    /// À moins d'½ tick de 90 kHz l'un de l'autre.
    fn near(a: Exact, b: Exact) -> bool {
        Exact::cmp_num(a, b).abs() * 180_000 < a.den * b.den
    }

    fn ticks(self) -> f64 {
        self.num as f64 * 90_000.0 / self.den as f64
    }
}

/// Repère d'une piste : `(dts + cts − media_time)·T_film + vide·T_piste` sur `T_piste·T_film`.
struct ExactTimeline {
    tp: i128,
    tf: i128,
    media_time: i128,
    empty: i128,
}

impl ExactTimeline {
    fn of(track: &ma_bmff::Track, movie_timescale: u32) -> ExactTimeline {
        let mut empty = 0i128;
        let mut media_time = 0i128;
        for e in &track.edits {
            if e.media_time == -1 {
                empty += i128::from(e.duration);
            } else {
                media_time = i128::from(e.media_time);
                break;
            }
        }
        ExactTimeline {
            tp: i128::from(track.timescale),
            tf: i128::from(movie_timescale),
            media_time,
            empty,
        }
    }

    fn at(&self, t: i128) -> Exact {
        Exact {
            num: (t - self.media_time) * self.tf + self.empty * self.tp,
            den: self.tp * self.tf,
        }
    }
}

/// Pistes et échantillons d'un fichier, d'après `ma_bmff` (tables) : `(piste, échantillons)`.
fn tables(path: &Path) -> (u32, Vec<(ma_bmff::Track, Vec<ma_bmff::Sample>)>) {
    let data = std::fs::read(path).unwrap();
    let never = AtomicBool::new(false);
    let limits = ma_bmff::Limits::default();
    let tree = ma_bmff::read_tree(&data, 0..data.len() as u64, &limits, &never).unwrap();
    let movie = ma_bmff::parse_movie(&data, &tree, &limits, &never).unwrap();
    let mut budget = ma_bmff::SampleBudget::new(&limits);
    let tracks = movie
        .tracks
        .iter()
        .map(|t| {
            let list = ma_bmff::samples(&data, &tree, t, &limits, &mut budget, &never).unwrap();
            (t.clone(), list.samples)
        })
        .collect();
    (movie.timescale, tracks)
}

/// Pour chaque image (ordre de présentation), les trames de chaque piste audio dont l'intervalle
/// exact recoupe celui de l'image sont celles rendues ; à une limite à moins d'½ tick, les deux
/// réponses sont admises ; statut `Complete` (index fini). Rend le nombre de trames rendues.
fn check_alignment_against_tables(path: &Path) -> usize {
    let m = indexed(path);
    assert!(m.progress().complete);
    let video = m.videos()[0].id;
    let (ts, tracks) = tables(path);
    let (vt, vs) = tracks.iter().find(|(t, _)| t.track_id == video).unwrap();
    let vtl = ExactTimeline::of(vt, ts);
    let mut pres: Vec<Exact> = vs
        .iter()
        .map(|s| vtl.at(i128::from(s.dts) + i128::from(s.cts_offset)))
        .collect();
    pres.sort_by(|a, b| Exact::cmp_num(*a, *b).cmp(&0));
    let audio: Vec<(u32, Vec<(Exact, Exact)>)> = tracks
        .iter()
        .filter(|(t, _)| &t.handler == b"soun")
        .map(|(t, ss)| {
            let tl = ExactTimeline::of(t, ts);
            let spans = ss
                .iter()
                .map(|s| {
                    let start = i128::from(s.dts) + i128::from(s.cts_offset);
                    (tl.at(start), tl.at(start + i128::from(s.duration)))
                })
                .collect();
            (t.track_id, spans)
        })
        .collect();
    assert!(!audio.is_empty());
    let mut shown = 0;
    for (k, &start) in pres.iter().enumerate() {
        // Dernière image : écart à la précédente.
        let end = if let Some(&e) = pres.get(k + 1) {
            e
        } else {
            let before = pres[k - 1];
            Exact {
                num: 2 * start.num * before.den - before.num * start.den,
                den: start.den * before.den,
            }
        };
        let al = m.alignment(video, k as u32).unwrap();
        assert_eq!(al.time, start.ticks().round() as i64, "image {k}");
        for (pid, spans) in &audio {
            let tu = al.tracks.iter().find(|t| t.pid == *pid).unwrap();
            assert_eq!(tu.status, AlignStatus::Complete, "image {k}, piste {pid}");
            assert_eq!(tu.unit, UnitKind::AudioFrame);
            let got: Vec<u64> = tu.units.iter().map(|u| u.seq).collect();
            shown += got.len();
            for (j, &(a, b)) in spans.iter().enumerate() {
                let inside = Exact::lt(a, end) && Exact::lt(start, b);
                let edge = Exact::near(a, end) || Exact::near(b, start);
                let listed = got.contains(&(j as u64));
                assert!(
                    listed == inside || edge,
                    "image {k}, piste {pid}, trame {j} : rendue {listed}, attendue {inside} \
                     ([{}, {}) contre [{}, {}))",
                    a.ticks(),
                    b.ticks(),
                    start.ticks(),
                    end.ticks()
                );
            }
        }
    }
    shown
}

// ------------------------------------------------------------------ tests

#[ma_trace::covers("MP4.DEMUX.02")]
#[test]
fn aac_ac3_two_audio_tracks() {
    let path = corpus_file("mp4_aac_ac3");
    let m = indexed(&path);
    let rows = tracks(&*m);
    let audio: Vec<(u32, TrackKind, UnitKind)> = rows
        .iter()
        .filter(|r| matches!(r.kind, TrackKind::Audio(_)))
        .map(|r| (r.pid, r.kind, r.unit))
        .collect();
    assert_eq!(
        audio,
        [
            (
                2,
                TrackKind::Audio(Some(AudioCodec::Aac)),
                UnitKind::AudioFrame
            ),
            (
                3,
                TrackKind::Audio(Some(AudioCodec::Ac3)),
                UnitKind::AudioFrame
            ),
        ]
    );
    for r in rows
        .iter()
        .filter(|r| matches!(r.kind, TrackKind::Audio(_)))
    {
        assert_eq!((r.program, r.stream_type), (0, 0));
        let want = ffprobe_stream_packets(&path, r.pid as u16);
        let got = units(&*m, r.pid);
        assert_eq!(got.len(), want.len(), "piste {}", r.pid);
        for (u, p) in got.iter().zip(&want) {
            assert_eq!(u.size, p.size, "piste {} trame {}", r.pid, u.seq);
            assert_eq!(Some(u.offset), p.pos, "piste {} trame {}", r.pid, u.seq);
            assert!(u.duration.is_some_and(|d| d > 0));
        }
    }
    // La vidéo analysée n'est pas une piste de la table.
    assert!(rows.iter().all(|r| r.pid != 1));
}

#[ma_trace::covers("MP4.DEMUX.02")]
#[test]
fn unknown_handler_track_listed() {
    let dir = tempfile::tempdir().unwrap();
    let data = TrackSpec {
        track_id: 7,
        handler: *b"abcd",
        timescale: 1000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Raw {
            fourcc: *b"abcd",
            body: vec![0, 0, 0, 0, 0, 0, 0, 1],
        }],
        samples: (0..5)
            .map(|i| SampleSpec {
                data: vec![0xAB; 10 + i],
                duration: 400,
                cts: 0,
                sync: true,
                entry: 1,
            })
            .collect(),
        edits: Vec::new(),
        length_size: 0,
    };
    let m = open_built(
        &build(&spec(vec![video_track(1, Vec::new()), data])),
        dir.path(),
        "abcd.mp4",
    );
    let rows = tracks(&*m);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].pid, rows[0].kind, rows[0].unit),
        (7, TrackKind::Data, UnitKind::Pes)
    );
    let listed = units(&*m, 7);
    assert_eq!(listed.len(), 5);
    let times: Vec<Option<i64>> = listed.iter().map(|u| u.time).collect();
    assert_eq!(
        times,
        [
            Some(0),
            Some(36_000),
            Some(72_000),
            Some(108_000),
            Some(144_000)
        ]
    );
    assert_eq!(listed[2].size, 12);
    // Rattachées à l'image qui les voit commencer (`StartsIn`).
    let frames = m.source(1).unwrap().len();
    let mut seen = Vec::new();
    for k in 0..frames {
        let al = m.alignment(1, k).unwrap();
        let t = al.tracks.iter().find(|t| t.pid == 7).unwrap();
        assert_eq!(t.status, AlignStatus::Complete);
        for u in &t.units {
            let x = u.time.unwrap();
            assert!(al.time <= x && x < al.time + al.duration, "image {k}");
            seen.push(u.seq);
        }
    }
    // Les unités au-delà de la dernière image ne sont rattachées à aucune.
    assert!(seen.contains(&1), "{seen:?}");
}

#[ma_trace::covers("MP4.ALIGN.01")]
#[test]
fn aligned_audio_overlaps_like_tables() {
    let shown = check_alignment_against_tables(&corpus_file("mp4_h264_aac"));
    assert!(shown > 250, "{shown} trames rendues");
}

#[ma_trace::covers("MP4.ALIGN.01")]
#[test]
fn per_track_edit_list_shifts_alignment() {
    let dir = tempfile::tempdir().unwrap();
    let video = video_track(1, edit(1024));
    let frames = video.samples.len();
    // Assez de trames pour couvrir la vidéo (3 600 / 1 920 trames par image).
    let audio = aac_track(2, frames * 2 + 4, edit(2048));
    let path = dir.path().join("elst.mp4");
    std::fs::write(&path, build(&spec(vec![video, audio]))).unwrap();
    let shown = check_alignment_against_tables(&path);
    assert!(shown > frames, "{shown} trames rendues");
    // Repère : la 1re trame est à −2 048 / 48 000 s, la 1re image à −1 024 / 90 000 s (avant
    // l'ordre de présentation).
    let m = indexed(&path);
    let u = units(&*m, 2);
    assert_eq!(u[0].time, Some(-3840));
    assert_eq!(u[0].raw_time, Some(-2048));
    assert_eq!(u[2].time, Some(0));
}

#[ma_trace::covers("MP4.TRACKID.01")]
#[test]
fn track_id_above_u16_end_to_end() {
    let m = indexed(&corpus_file("mp4_trackid_big"));
    let rows = tracks(&*m);
    assert!(rows.iter().any(|r| r.pid == 70_000));
    assert!(rows.iter().all(|r| r.pid != 4_464));
    assert_eq!(units(&*m, 70_000).len(), 470);
    assert_eq!(units(&*m, 4_464).len(), 0);
    let video = m.videos()[0].id;
    let al = m.alignment(video, 100).unwrap();
    assert_eq!(al.video_pid, video);
    let t = al.tracks.iter().find(|t| t.pid == 70_000).unwrap();
    assert_ne!(t.units.len(), 0);
    assert!(t.units.iter().all(|u| u.pid == 70_000));
    assert!(al.tracks.iter().all(|t| t.pid != 4_464));
    assert_eq!(m.store().track_segments(70_000).unwrap().len(), 1);
}

/// D2, F4 : unité d'un MP4 sans PTS 33 bits, instant brut signé ; unité d'un TS sans instant
/// brut ; schéma 17.
#[test]
fn raw_time_signed_pts33_none() {
    let path = corpus_file("mp4_h264_aac");
    let m = indexed(&path);
    let (ts, tracks) = tables(&path);
    let (t, ss) = tracks.iter().find(|(t, _)| &t.handler == b"soun").unwrap();
    let tl = ma_bmff::Timeline::of(t, ts);
    let raw = tl.raw_presentation(ss[0].dts, ss[0].cts_offset);
    let u = &units(&*m, t.track_id)[0];
    assert_eq!(u.pts33, None);
    assert_eq!(u.raw_time, Some(raw));
    // Amorce AAC de FFmpeg (`elst`) : la 1re trame est avant zéro.
    assert!(raw < 0, "{raw}");
    assert!(u.time.is_some_and(|x| x < 0));
    let ts_file = indexed(&corpus_file("ts_tracks"));
    let tu = &units(&*ts_file, 0x101)[0];
    assert!(tu.pts33.is_some());
    assert_eq!(tu.raw_time, None);
    assert_eq!(ma_store::SCHEMA_VERSION, "28");
}

/// Point d'attention 4 : un MP4 audio seul s'ouvre (`Opener` compris), sans vidéo, ses pistes et
/// trames listées, message `mp4-no-video`.
#[test]
fn audio_only_mp4_opens_without_video() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audio.m4a");
    let mut s = spec(vec![aac_track(1, 300, Vec::new())]);
    s.ftyp = Some((*b"M4A ", vec![*b"M4A ", *b"isom"]));
    std::fs::write(&path, build(&s)).unwrap();
    let opener = Opener::new(
        Arc::new(registry()),
        workspace(),
        Arc::new(FsResolver),
        StoreOptions::default(),
    );
    let task = opener.start(Location::File(path.clone()));
    assert_ne!(task.wait(WAIT), OpenStatus::Opening);
    let m = task.take_ready().unwrap().expect("ouverture réussie");
    wait_end(&*m).unwrap();
    assert_eq!(m.videos().len(), 0);
    assert!(m.progress().complete);
    let rows = tracks(&*m);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, TrackKind::Audio(Some(AudioCodec::Aac)));
    assert_eq!(units(&*m, 1).len(), 300);
    let msgs = messages(&*m);
    let info = with_id(&msgs, "mp4-no-video");
    assert_eq!(info.len(), 1);
    assert_eq!(info[0].severity, ma_core::Severity::Info);
}

/// Identifiant en double, quelle que soit la piste : la 2e est écartée, constat.
#[test]
fn duplicate_track_id_any_track() {
    let dir = tempfile::tempdir().unwrap();
    let m = open_built(
        &build(&spec(vec![
            video_track(1, Vec::new()),
            aac_track(2, 50, Vec::new()),
            aac_track(2, 20, Vec::new()),
            aac_track(1, 20, Vec::new()),
        ])),
        dir.path(),
        "dup.mp4",
    );
    assert_eq!(m.videos().len(), 1);
    let rows = tracks(&*m);
    assert_eq!(rows.iter().map(|r| r.pid).collect::<Vec<_>>(), [2]);
    assert_eq!(units(&*m, 2).len(), 50);
    assert_eq!(with_id(&messages(&*m), "mp4-track-id-duplicate").len(), 2);
}

/// I1 : une piste non vidéo dont un instant recule au-delà de la fenêtre de lecture anticipée
/// (l'horizon publié l'a déjà dépassé) est signalée une fois (`mp4-track-order`).
#[test]
fn non_video_track_going_back_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let data = TrackSpec {
        track_id: 7,
        handler: *b"meta",
        timescale: 1000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Raw {
            fourcc: *b"abcd",
            body: vec![0, 0, 0, 0, 0, 0, 0, 1],
        }],
        samples: (0..10_000)
            .map(|i| SampleSpec {
                data: vec![1; 2],
                duration: 10,
                cts: if i == 9_500 { -95_000 } else { 0 },
                sync: true,
                entry: 1,
            })
            .collect(),
        edits: Vec::new(),
        length_size: 0,
    };
    let m = open_built(
        &build(&spec(vec![video_track(1, Vec::new()), data])),
        dir.path(),
        "back.mp4",
    );
    let msgs = messages(&*m);
    let warn = with_id(&msgs, "mp4-track-order");
    assert_eq!(warn.len(), 1);
    assert_eq!(warn[0].severity, ma_core::Severity::Warning);
    assert!(
        warn[0]
            .params
            .iter()
            .any(|(k, v)| k == "track" && *v == ma_core::Param::UInt(7))
    );
    assert_eq!(units(&*m, 7).len(), 10_000);
}

/// I2 : un MP4 sans `moov` (téléchargement coupé : `ftyp` et `mdat` tronqué) n'a aucune piste :
/// l'ouverture échoue toujours (`NoVideo`), elle ne rend pas une session vide.
#[test]
fn mp4_without_moov_still_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut.mp4");
    let mut bytes = vec![0, 0, 0, 20];
    bytes.extend(b"ftypisom");
    bytes.extend([0, 0, 2, 0]);
    bytes.extend(b"isom");
    bytes.extend([0, 0, 0x10, 0]);
    bytes.extend(b"mdat");
    bytes.extend([0u8; 1000]);
    std::fs::write(&path, bytes).unwrap();
    let opener = Opener::new(
        Arc::new(registry()),
        workspace(),
        Arc::new(FsResolver),
        StoreOptions::default(),
    );
    let task = opener.start(Location::File(path));
    assert_ne!(task.wait(WAIT), OpenStatus::Opening);
    assert!(matches!(
        task.take_ready().unwrap().err(),
        Some(OpenError::NoVideo)
    ));
}

/// Mineur : une piste non vidéo coupée (échantillons au-delà de la fin du fichier) laisse les
/// images d'après la coupe `Partial`, celles d'avant `Complete`.
#[test]
fn cut_track_leaves_later_frames_partial() {
    let dir = tempfile::tempdir().unwrap();
    let video = video_track(1, Vec::new());
    let n = video.samples.len();
    let mut bytes = build(&spec(vec![video, aac_track(2, 2 * n, Vec::new())]));
    // Fin du `mdat` : trames audio seules (morceaux entrelacés, l'audio en a deux fois plus).
    bytes.truncate(bytes.len() - 16 * (n / 2));
    let m = open_built(&bytes, dir.path(), "cut.mp4");
    let msgs = messages(&*m);
    // Constaté par `check_movie` (échantillon des tables), pas redit par le lecteur.
    assert_eq!(with_id(&msgs, "mp4-sample-out-of-file").len(), 1);
    assert_eq!(with_id(&msgs, "mp4-samples-beyond-file").len(), 0);
    assert_eq!(m.source(1).unwrap().len() as usize, n);
    let audio = units(&*m, 2);
    let last = audio.last().unwrap();
    let cut = last.time.unwrap() + i64::from(last.duration.unwrap());
    let (mut partial, mut complete) = (0, 0);
    for k in 0..n as u32 {
        let al = m.alignment(1, k).unwrap();
        let tu = al.tracks.iter().find(|t| t.pid == 2).unwrap();
        if al.time + al.duration > cut {
            assert_eq!(tu.status, AlignStatus::Partial, "image {k}");
            partial += 1;
        } else {
            assert_eq!(tu.status, AlignStatus::Complete, "image {k}");
            complete += 1;
        }
    }
    assert!(partial > 0 && complete > 0, "{partial} {complete}");
}

/// Mineur : pendant l'indexation, une réponse `Complete` est déjà la réponse finale.
#[ma_trace::covers("MP4.ALIGN.01")]
#[test]
fn complete_during_indexing_is_final() {
    let dir = tempfile::tempdir().unwrap();
    let mut video = video_track(1, Vec::new());
    let one = video.samples.clone();
    for _ in 0..15 {
        video.samples.extend(one.iter().cloned());
    }
    let n = video.samples.len();
    let path = dir.path().join("long.mp4");
    std::fs::write(
        &path,
        build(&spec(vec![video, aac_track(2, 2 * n, Vec::new())])),
    )
    .unwrap();
    let m = open_file(&path);
    let mut seen = Vec::new();
    let t0 = Instant::now();
    while m.index_end().is_none() {
        assert!(t0.elapsed() < WAIT);
        let published = m.source(1).map_or(0, |s| s.len());
        for k in (0..published).step_by(37) {
            if let Ok(al) = m.alignment(1, k)
                && let Some(t) = al.tracks.iter().find(|t| t.pid == 2)
                && t.status == AlignStatus::Complete
            {
                seen.push((k, t.units.clone()));
            }
        }
    }
    wait_end(&*m).unwrap();
    for (k, units) in seen {
        let al = m.alignment(1, k).unwrap();
        let t = al.tracks.iter().find(|t| t.pid == 2).unwrap();
        assert_eq!(t.units, units, "image {k}");
    }
}

/// Borne de l'espace de travail sur un MP4 (parité avec le TS) : les unités audio comptent comme
/// les images (fichier sans vidéo, ou à très peu d'images) ; atteinte, l'indexation s'arrête avec
/// `store-workspace-full` et la fin `WorkspaceFull`.
#[ma_trace::covers("WORK.MAX.01")]
#[test]
fn workspace_full_stops_mp4_index_on_audio_units() {
    let dir = tempfile::tempdir().unwrap();
    let cases = [
        ("audio.m4a", vec![aac_track(2, 20_000, Vec::new())]),
        (
            "few_frames.mp4",
            vec![video_track(1, Vec::new()), aac_track(2, 20_000, Vec::new())],
        ),
    ];
    for (name, tracks) in cases {
        let path = dir.path().join(name);
        std::fs::write(&path, build(&spec(tracks))).unwrap();
        let ws = workspace();
        ws.set_max_bytes(Some(1));
        let m = registry()
            .open(
                Location::File(path),
                Arc::new(FsResolver),
                &ws,
                StoreOptions::default(),
            )
            .unwrap();
        let end = wait_end(&*m);
        assert!(
            matches!(end, Err(OpenError::WorkspaceFull)),
            "{name} : {end:?}"
        );
        let n = units(&*m, 2).len();
        assert!(n < 20_000, "{name} : {n} unités");
        let msgs = messages(&*m);
        assert_eq!(with_id(&msgs, "store-workspace-full").len(), 1, "{name}");
        m.close();
    }
}
