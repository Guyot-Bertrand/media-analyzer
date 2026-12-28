//! Analyse de timing (M8f) : TS, MP4 et ES ouverts par le registre, courbes et règles relues en base.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ma_bits::{BitWriter, escape};
use ma_core::{AxisTime, Codec, Severity, StampFlags};
use ma_io::{IoError, Locality, ReadAt, Source, SourceImpl};
use ma_open::{
    CheckError, FsResolver, Launch, Location, MediaFile, OpenOptions, Registry, Resolver,
    TimingOptions,
};
use ma_store::{
    CurveId, CurveInfoRow, CurveStats, EpisodeRow, MessageFilter, PageFrom, ReadLane,
    RuleResultRow, RuleUnjudgedRow, RunId, RunKind, RunStatus, StoreOptions, Workspace,
};
use ma_testkit::bmff::{
    DefaultsIn, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, aac_esds, build,
    es_samples, shift_tfdt,
};
use ma_testkit::tstd_mux::{
    AUDIO_PID, PCR_PID, PacketPlan, TestAu, TstdMux, VIDEO_PID as PID, slot_tick,
};
use ma_testkit::{all, corpus_file, corpus_file_if_present};
use ma_timing::{Families, UnjudgedWhy};
use ma_trace::covers;

const VIDEO: u32 = PID as u32;
const MS: i64 = 27_000;
/// Débit des flux fabriqués : un paquet toutes les 7,52 ms.
const RATE: u64 = 200_000;
const OWN: StampFlags = StampFlags::PTS.with(StampFlags::OWN_PES);
const BOTH: StampFlags = OWN.with(StampFlags::DTS);

// ------------------------------------------------------------------ flux fabriqués

fn nal(header: u8, w: BitWriter) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1, header];
    v.extend(escape(&w.finish()));
    v
}

/// SPS 0 et PPS 0 ; `fixed` : images par seconde (numérateur, dénominateur), déclarées fixes.
fn sets(fixed: Option<(u64, u64)>) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(24, 0x4D_00_28);
    w.ue(0);
    w.ue(0); // log2_max_frame_num_minus4
    w.ue(0); // pic_order_cnt_type
    w.ue(2); // log2_max_pic_order_cnt_lsb_minus4
    w.ue(1);
    w.u(1, 0);
    w.ue(7);
    w.ue(7);
    w.u(2, 0b11); // frame_mbs_only_flag, direct_8x8_inference_flag
    w.u(1, 0); // rognage
    w.u(1, u64::from(fixed.is_some()));
    if let Some((num, den)) = fixed {
        w.u(4, 0); // aspect, overscan, signal, chroma
        w.u(1, 1);
        w.u(32, den);
        w.u(32, 2 * num);
        w.u(1, 1); // fixed_frame_rate_flag
        w.u(4, 0); // nal_hrd, vcl_hrd, pic_struct, restriction
    }
    let sps = nal(0x67, w);
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(0);
    w.u(2, 0);
    w.ue(0);
    w.ue(0);
    w.ue(0);
    w.u(3, 0);
    w.se(0);
    w.se(0);
    w.se(0);
    w.u(3, 0b100); // deblocking_filter_control_present_flag
    [sps, nal(0x68, w)].concat()
}

/// Access unit : IDR et ses jeux, sinon P de référence ; rangs depuis l'IDR, en décodage et en
/// présentation.
fn picture(fixed: Option<(u64, u64)>, decode: u64, shown: u64) -> Vec<u8> {
    let idr = decode == 0;
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(if idr { 7 } else { 5 });
    w.ue(0);
    w.u(4, decode % 16);
    if idr {
        w.ue(0);
    }
    w.u(6, (2 * shown) % 64);
    w.u(if idr { 2 } else { 3 }, 0);
    w.se(0);
    w.ue(1);
    w.u(16, 0xA5A5);
    let mut au = vec![0, 0, 0, 1, 0x09, 0xF0];
    if idr {
        au.extend(sets(fixed));
    }
    au.extend(nal(if idr { 0x65 } else { 0x41 }, w));
    au
}

const GOP: u64 = 100;

/// `n` images sans réordonnancement ; `pts` : horodatage (90 kHz) de chacune.
fn plain(n: u64, fixed: Option<(u64, u64)>, pts: impl Fn(i64) -> i64) -> Vec<TestAu> {
    (0..n)
        .map(|i| TestAu {
            bytes: picture(fixed, i % GOP, i % GOP),
            pts: pts(i64::try_from(i).unwrap()),
            dts: None,
            stamps: OWN,
        })
        .collect()
}

/// PTS à 25 images par seconde depuis 1 s, en retard de `ppm`.
fn at_25(ppm: i64) -> impl Fn(i64) -> i64 {
    move |i| 90_000 + i * 3_600 + (i * 3_600 * ppm).div_euclid(1_000_000)
}

/// Un paquet par image, le plus près de `at` (ticks de 27 MHz).
fn plan(aus: &[TestAu], at: impl Fn(i64) -> i64) -> Vec<PacketPlan> {
    let slot = |t: i64| u64::try_from(t).unwrap() * RATE / (188 * 8 * 27_000_000);
    let pes = |au: &TestAu| {
        let stamps = if au.stamps.dts() {
            10
        } else {
            5 * usize::from(au.stamps.pts())
        };
        9 + stamps + usize::from(au.stamps.trick()) + au.bytes.len()
    };
    let one = |(i, au): (i64, &TestAu)| {
        let payload = pes(au);
        PacketPlan {
            at: slot_tick(RATE, slot(at(i))),
            pid: PID,
            adaptation: u8::try_from(184 - payload).unwrap(),
            payload,
            duplicate: false,
        }
    };
    (0..).zip(aus).map(one).collect()
}

fn mux(aus: Vec<TestAu>) -> TstdMux {
    TstdMux::constant(RATE).video(Codec::H264, aus)
}

// ------------------------------------------------------------------ ouverture et lecture

struct Open {
    media: Box<dyn MediaFile>,
    _dir: tempfile::TempDir,
}

fn wait_indexed(media: &dyn MediaFile) {
    let t0 = Instant::now();
    while !media.progress().complete {
        assert!(t0.elapsed() < Duration::from_secs(300), "indexation");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn open_with(path: &Path, resolver: Arc<dyn Resolver>) -> Box<dyn MediaFile> {
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp_opts(OpenOptions {
        syntax: Launch::OnDemand,
        ..OpenOptions::default()
    })
    .open(
        Location::File(path.to_path_buf()),
        resolver,
        &ws,
        StoreOptions::default(),
    )
    .unwrap();
    wait_indexed(media.as_ref());
    media
}

fn open(name: &str, bytes: &[u8]) -> Open {
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    Open {
        media: open_with(&path, Arc::new(FsResolver)),
        _dir: dir,
    }
}

fn ts(mux: TstdMux) -> Open {
    open("t.ts", &mux.build().0)
}

/// Résultats d'une analyse.
#[derive(Debug)]
struct Seen {
    run: RunId,
    infos: Vec<CurveInfoRow>,
    cadence: Option<(u64, u64, String)>,
    audio: Option<u32>,
    segments: Vec<String>,
    /// Cadence de référence de chaque tronçon.
    rates: Vec<Option<(u64, u64, String)>>,
    end: AxisTime,
    episodes: Vec<EpisodeRow>,
    rules: Vec<RuleResultRow>,
    unjudged: Vec<RuleUnjudgedRow>,
}

impl Seen {
    fn stats(&self, id: CurveId) -> Result<CurveStats, &str> {
        let info = self.infos.iter().find(|i| i.curve == id).unwrap();
        info.stats.as_ref().map(|s| *s).map_err(String::as_str)
    }

    /// Règles en défaut, une entrée par épisode.
    fn faults(&self) -> Vec<&str> {
        self.episodes.iter().map(|e| e.rule.as_str()).collect()
    }

    fn whys(&self, rule: &str) -> Vec<&str> {
        let of = self.unjudged.iter().filter(|u| u.rule == rule);
        of.map(|u| u.why.as_str()).collect()
    }

    fn judged(&self, rule: &str) -> bool {
        self.rules.iter().any(|r| r.rule == rule && r.judged)
    }
}

fn at(threshold_ms: u32) -> TimingOptions {
    TimingOptions {
        threshold_ms,
        families: Families::default(),
    }
}

fn status(media: &dyn MediaFile, video: u32) -> RunStatus {
    let info = media
        .store()
        .track_run_info_on(ReadLane::Query, RunKind::Timing, video);
    info.unwrap().unwrap().status
}

fn analysed(media: &dyn MediaFile, video: u32, audio: Option<u32>, threshold_ms: u32) -> Seen {
    let timing = media.timing_analysis().unwrap();
    let run = timing
        .run(video, audio, at(threshold_ms), &|| false)
        .unwrap();
    let failure = timing.failure(video);
    assert_eq!(status(media, video), RunStatus::Complete, "{failure:?}");
    let store = media.store();
    let info = store.timing_info(run, video).unwrap().unwrap();
    let segments = store.curve_segments(run, video).unwrap();
    let (rules, unjudged) = store.rule_results(run, video).unwrap();
    Seen {
        run,
        infos: store.curve_infos(run, video).unwrap(),
        cadence: info.cadence,
        audio: info.audio,
        end: segments.last().map_or(AxisTime(0), |s| s.end),
        rates: segments.iter().map(|s| s.cadence.clone()).collect(),
        segments: segments.into_iter().map(|s| s.cause).collect(),
        episodes: store.episodes(run, video).unwrap(),
        rules,
        unjudged,
    }
}

fn seen(media: &Open) -> Seen {
    analysed(media.media.as_ref(), VIDEO, None, 40)
}

/// Aucun défaut d'aucune règle.
fn assert_clean(s: &Seen) {
    assert_eq!(s.faults(), Vec::<&str>::new(), "{s:#?}");
}

// ------------------------------------------------------------------ TS

/// Horloge du codeur en avance de 660 ms par heure sur celle du multiplexeur : la marge fond d'autant,
/// et passe une seule fois sous le seuil.
#[covers("TIME.BASE.02", "TIME.MARGIN.01")]
#[test]
fn ts_drift_660_end_to_end() {
    let nominal = |i: i64| (100 + 40 * i) * MS;
    let pts = |i: i64| {
        let t = 40 * i;
        (100 + t + 130) * 90 - t * 90 * 660 / 3_600_000
    };
    let aus = plain(15_000, Some((25, 1)), pts);
    let places = plan(&aus, nominal);
    let media = ts(mux(aus).place(places));
    let s = seen(&media);

    let margin = s.stats(CurveId::Margin).unwrap();
    let slope = margin.slope_ms_per_hour.unwrap();
    assert!((slope + 660.0).abs() < 10.0, "{slope}");
    assert!((10 * MS..20 * MS).contains(&margin.min), "{margin:?}");
    let cadence = s.stats(CurveId::Cadence).unwrap();
    let slope = cadence.slope_ms_per_hour.unwrap();
    assert!((slope + 660.0).abs() < 5.0, "{slope}");
    assert_eq!(s.cadence, Some((25, 1, "declared".into())));
    assert_eq!(s.stats(CurveId::Av), Err("no-audio"));

    let low: Vec<_> = s
        .episodes
        .iter()
        .filter(|e| e.rule == "tim-margin-low")
        .collect();
    assert_eq!(low.len(), 1, "{:?}", s.episodes);
    assert_eq!(low[0].severity, Severity::Warning);
    assert_eq!(low[0].worst, margin.min);
    assert!(low[0].message.is_some());
    assert_eq!(s.faults().len(), 2, "{:?}", s.faults());
    assert_eq!(s.segments, ["start"]);
    let ten_minutes = 600_000 * MS;
    assert!((s.end.0 - ten_minutes).abs() < 200 * MS, "{:?}", s.end);

    // La marge d'une image, contre l'instant que le multiplexeur donne à son paquet.
    let from = AxisTime(0);
    let store = media.media.store();
    let curve = store.curve(s.run, VIDEO, CurveId::Margin, from, s.end, 1_000);
    let lowest = curve.unwrap().iter().map(|p| p.min).min();
    assert_eq!(lowest, Some(margin.min));
}

/// PID du PCR à part ; la marge est celle du dernier octet, d'après les instants du multiplexeur.
#[covers("TIME.MARGIN.01")]
#[test]
fn video_without_own_pcr_pid() {
    let aus = plain(100, Some((25, 1)), at_25(0));
    let stamps: Vec<_> = aus.iter().map(|a| a.pts * 300).collect();
    let (bytes, arrivals) = mux(aus).build();
    let video = |p: &&[u8]| u16::from_be_bytes([p[1] & 0x1F, p[2]]) == PID;
    let byte = |n: usize| arrivals[n] + 187 * 8 * 27_000_000 / i64::try_from(RATE).unwrap();
    let packets = bytes.chunks(188).enumerate();
    let mut ends = Vec::new();
    for (n, p) in packets.filter(|p| video(&p.1)) {
        if p[1] & 0x40 == 0 {
            ends.pop();
        }
        ends.push(byte(n));
    }
    let want = stamps.iter().zip(&ends).map(|(s, a)| s - a).min().unwrap();
    let s = seen(&open("t.ts", &bytes));
    let got = s.stats(CurveId::Margin).unwrap().min;
    assert!((got - want).abs() <= 2, "{got} {want}");
    assert_clean(&s);
}

/// Audio à 44,1 kHz synchrone : la durée arrondie d'une trame ne fait pas une dérive.
#[covers("TIME.AV.01")]
#[test]
fn audio_at_44100_does_not_drift() {
    let aus = plain(3_000, Some((25, 1)), at_25(0));
    let media = ts(mux(aus).audio_at(44_100, 4_600, 0));
    let s = seen(&media);
    assert_clean(&s);
    assert!(s.judged("tim-av-drift"), "{s:#?}");
    let av = s.stats(CurveId::Av).unwrap();
    assert!(av.max.max(-av.min) < MS, "{av:?}");
    assert!(av.slope_ms_per_hour.unwrap().abs() < 5.0, "{av:?}");
}

#[covers("TIME.AV.01")]
#[test]
fn late_audio_is_said_once() {
    let aus = plain(3_000, Some((25, 1)), at_25(0));
    let media = ts(mux(aus).audio(5_000, 1_800));
    let s = seen(&media);
    assert_eq!(s.faults(), ["tim-av-drift"]);
    let av = s.stats(CurveId::Av).unwrap();
    assert!((av.slope_ms_per_hour.unwrap() - 1_800.0).abs() < 10.0);
    assert!((58 * MS..61 * MS).contains(&av.max), "{av:?}");
    // Seuil à 0 : ces règles sont coupées, la courbe reste.
    let off = analysed(media.media.as_ref(), VIDEO, None, 0);
    assert_clean(&off);
    assert_eq!(off.stats(CurveId::Av), Ok(av));
}

/// Cadence non déclarée, à 300 ppm de 25 : sans référence, l'écart audio/vidéo inventerait 1 080 ms
/// par heure.
#[covers("TIME.AV.01")]
#[test]
fn undeclared_rate_gives_no_av_gap() {
    let media = ts(mux(plain(3_000, None, at_25(300))).audio(5_000, 0));
    let s = seen(&media);
    assert_clean(&s);
    assert_eq!(s.stats(CurveId::Av), Err("unknown-rate"));
    assert_eq!(s.cadence.as_ref().unwrap().2, "measured");
    assert_eq!(s.stats(CurveId::Cadence).unwrap().slope_ms_per_hour, None);
}

/// Jeux de paramètres lus jusqu'au dernier, où que tombe la fin de page : seul le dernier SPS change de
/// cadence.
#[test]
fn every_parameter_set_is_read() {
    for n in [31, 32, 33, 63, 64, 65, 127, 128, 129, 200] {
        let mut aus = plain(n + 1, None, at_25(0));
        for (i, au) in (0..).zip(&mut aus) {
            let fixed = if i == n { (50, 1) } else { (25, 1) };
            au.bytes = picture(Some(fixed), 0, 0);
            // Niveau 4 ou 4.1 : un nouveau contenu à chaque image.
            let level = au.bytes.windows(4).position(|w| w == [0x67, 0x4D, 0, 0x28]);
            au.bytes[level.unwrap() + 3] += u8::from(i % 2 == 1);
        }
        let media = ts(mux(aus));
        let rows = media.media.store().param_sets_all(VIDEO, None, 1_000);
        assert!(rows.unwrap().len() as u64 > n, "{n}");
        let s = seen(&media);
        assert_eq!(s.stats(CurveId::Cadence), Err("variable-rate"), "{n}");
    }
}

/// GOP pyramidal M = 4 (`P4 B2 b1 b3`) ; la 1re b d'un groupe sur dix n'a pas de PTS.
fn pyramid(groups: i64, (num, den): (i64, i64)) -> Vec<TestAu> {
    let time = |n: i64| 90_000 + n * 90_000 * den / num;
    let mut out = vec![(0, 0)];
    for g in 0..groups {
        let k = 4 * g;
        out.extend([(4, 1), (2, 2), (1, 3), (3, 4)].map(|(s, d)| (k + s, k + d)));
    }
    let au = |(shown, decode): (i64, i64)| {
        let bare = shown % 40 == 5;
        TestAu {
            bytes: picture(
                Some((num.unsigned_abs(), den.unsigned_abs())),
                decode.unsigned_abs(),
                shown.unsigned_abs(),
            ),
            pts: time(shown + 2),
            dts: (!bare).then(|| time(decode)),
            stamps: if bare { StampFlags::OWN_PES } else { BOTH },
        }
    };
    out.into_iter().map(au).collect()
}

/// L'estimation de l'index range l'image sans PTS après sa voisine, qui paraît alors en avance d'une
/// image. Aucune n'est accusée, et celles qui sont loin d'elles se jugent.
#[test]
fn neighbours_of_an_estimated_pts_are_not_judged() {
    for rate in [(24_000, 1_001), (25, 1)] {
        let aus = without_redundant_dts(pyramid(100, rate));
        let media = ts(mux(aus));
        let s = seen(&media);
        assert_clean(&s);
        for rule in ["tim-cadence-drift", "tim-cadence-step"] {
            assert!(s.whys(rule).contains(&"no-stamp"), "{rate:?} {s:#?}");
            assert!(s.judged(rule), "{rate:?} {rule}");
        }
        let cadence = s.stats(CurveId::Cadence).unwrap();
        assert!(cadence.partial && cadence.max < MS, "{cadence:?}");
    }
}

/// `aus` sans DTS égal au PTS : un DTS redondant serait un défaut à lui seul.
fn without_redundant_dts(mut aus: Vec<TestAu>) -> Vec<TestAu> {
    for au in &mut aus {
        if au.dts == Some(au.pts) {
            (au.dts, au.stamps) = (None, OWN);
        }
    }
    aus
}

/// Après une perte, la suite reprend à un rang quelconque : jamais sur une image à PTS estimé, ni près
/// d'elle. Une seule image d'écart (41,7 ms) accuserait tout le tronçon.
#[covers("TIME.BASE.02")]
#[test]
fn a_run_never_starts_near_an_estimated_pts() {
    let mut judged = 0;
    for from in (1_000..1_240).step_by(3) {
        let aus = without_redundant_dts(pyramid(100, (24_000, 1_001)));
        let s = seen(&ts(mux(aus).drop_packets(from..from + 12)));
        assert_eq!(s.faults(), Vec::<&str>::new(), "{from} {:?}", s.episodes);
        if s.judged("tim-cadence-drift") {
            judged += 1;
            let cadence = s.stats(CurveId::Cadence).unwrap();
            assert!(cadence.max < MS && cadence.min > -MS, "{from} {cadence:?}");
        }
    }
    assert!(judged > 60, "{judged}");
}

/// La toute première image n'a pas de PTS, dans un flux réordonné : c'est une faute, et la seule.
#[test]
fn first_estimated_pts_is_not_a_reference() {
    let mut aus = without_redundant_dts(pyramid(100, (24_000, 1_001)));
    (aus[0].dts, aus[0].stamps) = (None, StampFlags::OWN_PES);
    let s = seen(&ts(mux(aus)));
    assert_eq!(s.faults(), ["tim-pts-missing"], "{:?}", s.episodes);
    assert!(s.judged("tim-cadence-drift"));
    let cadence = s.stats(CurveId::Cadence).unwrap();
    assert!(cadence.max < MS && cadence.min > -MS, "{cadence:?}");
}

/// PTS trop rares pour qu'une image soit loin de toute estimation : rien ne se juge, et la raison est la
/// vraie, cadence déclarée ou non.
#[test]
fn sparse_pts_say_no_stamp() {
    for fixed in [Some((25, 1)), None] {
        let mut aus = plain(300, fixed, at_25(0));
        for (i, au) in aus.iter_mut().enumerate() {
            if i % 12 != 0 {
                au.stamps = StampFlags::OWN_PES;
            }
        }
        let s = seen(&ts(mux(aus).audio(480, 0)));
        assert_clean(&s);
        for (rule, curve) in [
            ("tim-cadence-drift", CurveId::Cadence),
            ("tim-av-drift", CurveId::Av),
        ] {
            assert!(!s.judged(rule), "{fixed:?} {rule}");
            assert_eq!(s.whys(rule), ["no-stamp"], "{fixed:?} {rule}");
            assert_eq!(s.stats(curve), Err("no-stamp"), "{fixed:?}");
        }
        assert_eq!(s.whys("tim-cadence-step"), ["no-stamp"], "{fixed:?}");
    }
}

/// Champ d'une paire, une access unit par champ ; `decode` : rang de l'image depuis l'IDR.
fn field(decode: u64, bottom: bool) -> Vec<u8> {
    let idr = decode == 0;
    let mut au = vec![0, 0, 0, 1, 0x09, 0xF0];
    if idr && !bottom {
        let mut w = BitWriter::new();
        w.u(24, 0x4D_00_28);
        for v in [0, 0, 0, 2, 1] {
            w.ue(v);
        }
        w.u(1, 0);
        w.ue(7);
        w.ue(3);
        w.u(1, 0); // frame_mbs_only_flag
        w.u(1, 0); // mb_adaptive_frame_field_flag
        w.u(1, 1); // direct_8x8_inference_flag
        w.u(1, 0); // rognage
        w.u(1, 1); // VUI
        w.u(4, 0);
        w.u(1, 1);
        w.u(32, 1);
        w.u(32, 50);
        w.u(1, 1);
        w.u(4, 0);
        let sps = nal(0x67, w);
        let all = sets(None);
        let pps = all.windows(5).position(|w| w == [0, 0, 0, 1, 0x68]);
        au.extend(sps);
        au.extend(&all[pps.unwrap()..]);
    }
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(if idr { 7 } else { 5 });
    w.ue(0);
    w.u(4, decode % 16);
    w.u(1, 1); // field_pic_flag
    w.u(1, u64::from(bottom));
    if idr {
        w.ue(0);
    }
    w.u(6, (2 * decode + u64::from(bottom)) % 64);
    w.u(if idr { 2 } else { 3 }, 0);
    w.se(0);
    w.ue(1);
    w.u(16, 0xA5A5);
    au.extend(nal(if idr { 0x65 } else { 0x41 }, w));
    au
}

/// Paires de champs à 25 images par seconde ; `second_only` : paires dont seul le second champ a un
/// PES, et son PTS.
fn field_pairs(n: u64, second_only: impl Fn(u64) -> bool) -> Vec<TestAu> {
    let au = |i: u64, bottom: bool| {
        let late = second_only(i);
        let pts = 90_000 + i64::try_from(i).unwrap() * 3_600 + 1_800 * i64::from(bottom);
        TestAu {
            bytes: field(i % GOP, bottom),
            pts,
            dts: None,
            stamps: if late && !bottom {
                StampFlags::NONE
            } else {
                OWN
            },
        }
    };
    (0..n).flat_map(|i| [au(i, false), au(i, true)]).collect()
}

/// Le PTS d'une paire peut être celui de son second champ, vingt millisecondes plus tard : elle ne sert
/// pas de référence non plus.
#[test]
fn a_run_never_starts_on_a_second_field() {
    for from in (1_000..1_130).step_by(10) {
        let whole = mux(field_pairs(400, |i| i % 3 == 1));
        let media = ts(whole.drop_packets(from..from + 12));
        let s = analysed(media.media.as_ref(), VIDEO, None, 10);
        assert_eq!(s.faults(), Vec::<&str>::new(), "{from} {:?}", s.episodes);
        assert!(s.judged("tim-cadence-drift"));
        assert!(s.whys("tim-cadence-drift").contains(&"second-field"));
    }
}

/// Paire arrivée après le DTS de son premier champ : le second a le sien, inconnu.
#[test]
fn late_field_pair_is_not_accused() {
    let aus = field_pairs(100, |_| false);
    // La 50e paire et les suivantes arrivent 20 ms trop tard, un paquet par champ.
    let places = plan(&aus, |i| match i {
        100..146 => (1_000 + 20 * 100 + 20 + 15 * (i - 100)) * MS,
        _ => (800 + 20 * i) * MS,
    });
    let s = seen(&ts(mux(aus).place(places)));
    assert!(!s.faults().contains(&"buf-late"), "{:?}", s.episodes);
    let whys = s.whys("buf-late");
    assert!(whys.contains(&"second-field"), "{whys:?}");
}

/// Deux programmes bout à bout, sans cadence déclarée : chaque tronçon a la sienne, et se juge.
#[covers("TIME.BASE.02")]
#[test]
fn each_segment_has_its_own_rate() {
    let mut aus = plain(1_500, None, at_25(0));
    for (i, au) in (0..).zip(&mut aus).skip(750) {
        au.pts = 90_000_000 + (i - 750) * 3_000;
    }
    let packet = u64::try_from(30_600 * MS).unwrap() * RATE / (188 * 8 * 27_000_000);
    let media = ts(mux(aus).discontinuity_at(packet, 90_000_000 - 54_000));
    let s = seen(&media);
    assert_clean(&s);
    assert_eq!(s.segments, ["start", "pcr-discontinuity"]);
    assert!(s.judged("tim-cadence-drift") && s.judged("tim-cadence-step"));
    let cadence = s.stats(CurveId::Cadence).unwrap();
    assert!(cadence.max < MS && cadence.min > -MS, "{cadence:?}");
    let rates: Vec<_> = s.rates.iter().flatten().map(|r| (r.0, r.1)).collect();
    assert_eq!(rates, [(25, 1), (30, 1)]);
}

/// Cadence reconnue dans un tronçon, seulement mesurée dans l'autre : l'écart audio/vidéo se juge dans le
/// premier, et le second est dit.
#[covers("TIME.AV.01")]
#[test]
fn av_gap_is_left_out_where_the_rate_is_measured() {
    let mut aus = plain(1_500, None, at_25(0));
    for (i, au) in (0..).zip(&mut aus).skip(750) {
        let i = i - 750;
        au.pts = 90_000_000 + i * 3_600 + i * 3_600 * 300 / 1_000_000;
    }
    let packet = u64::try_from(30_600 * MS).unwrap() * RATE / (188 * 8 * 27_000_000);
    let whole = mux(aus).discontinuity_at(packet, 90_000_000 - 54_000);
    let s = seen(&ts(whole.audio(1_200, 0)));
    assert_clean(&s);
    assert!(s.judged("tim-av-drift"));
    assert!(s.whys("tim-av-drift").contains(&"unknown-rate"));
    let sources: Vec<_> = s.rates.iter().flatten().map(|r| r.2.as_str()).collect();
    assert_eq!(sources, ["recognised", "measured"]);
}

/// Cadence non déclarée qui change sans coupure, ou s'écarte un court moment : variable, jamais un défaut.
/// Le reste du fichier garderait sinon l'écart pris pendant le passage.
#[covers("TIME.BASE.02")]
#[test]
fn a_rate_that_changes_is_variable() {
    let half = |i: i64| 90_000 + i.min(750) * 3_600 + (i - 750).max(0) * 3_000;
    let close = |i: i64| 90_000 + i * 3_750 + (i - 3_000).max(0) * 15 / 4;
    // Dix images à 30 par seconde : 110 ppm sur dix minutes, sous le seuil de la cadence reconnue.
    let short = |i: i64| 90_000 + i * 3_600 - (i - 7_000).clamp(0, 10) * 600;
    let tail = |i: i64| 90_000 + i * 3_600 - (i - 1_450).max(0) * 600;
    let slow = |i: i64| 90_000 + i * 3_600 + (i - 700).clamp(0, 40) * 3_600;
    let cases: [(u64, &dyn Fn(i64) -> i64); 5] = [
        (1_500, &half),
        (6_000, &close),
        (15_000, &short),
        (1_500, &tail),
        (1_500, &slow),
    ];
    for (n, (count, pts)) in cases.into_iter().enumerate() {
        let s = seen(&ts(mux(plain(count, None, pts))));
        assert_eq!(s.faults(), Vec::<&str>::new(), "cas {n} {:?}", s.episodes);
        assert_eq!(s.stats(CurveId::Cadence), Err("variable-rate"), "cas {n}");
        assert_eq!(s.stats(CurveId::Av), Err("variable-rate"), "cas {n}");
    }
}

/// Un tronçon à cadence variable parmi d'autres : la règle juge les autres, et dit ce qu'elle laisse.
#[test]
fn a_variable_segment_is_said() {
    let mut aus = plain(1_500, None, at_25(0));
    for (i, au) in (0..).zip(&mut aus).skip(750) {
        let i = i - 750;
        au.pts = 90_000_000 + i.min(400) * 3_000 + (i - 400).max(0) * 3_600;
    }
    let packet = u64::try_from(30_600 * MS).unwrap() * RATE / (188 * 8 * 27_000_000);
    let media = ts(mux(aus).discontinuity_at(packet, 90_000_000 - 54_000));
    let s = seen(&media);
    assert_clean(&s);
    for rule in ["tim-cadence-drift", "tim-cadence-step"] {
        assert!(s.judged(rule));
        assert!(s.whys(rule).contains(&"variable-rate"), "{:?}", s.unjudged);
    }
    assert!(s.stats(CurveId::Cadence).unwrap().partial);
    assert_eq!(s.rates.iter().flatten().count(), 1);
}

/// Quelques images absentes ne font pas une cadence variable : le défaut est dit.
#[covers("TIME.BASE.02")]
#[test]
fn a_missing_picture_is_still_said() {
    let hole = |i: i64| 90_000 + (i + i64::from(i >= 700)) * 3_600;
    let s = seen(&ts(mux(plain(15_000, None, hole))));
    assert_eq!(s.faults(), ["tim-cadence-step"], "{:?}", s.episodes);
    assert_eq!(s.episodes[0].first_idx, 700);
}

/// Horodatages à `fps` images par seconde, sans les images que `skipped` désigne ; `n` : images restantes.
fn with_holes(n: usize, fps: i64, skipped: impl Fn(i64) -> bool) -> Vec<i64> {
    let kept = (0..).filter(|&i| !skipped(i)).take(n);
    kept.map(|i| 90_000 + i * 90_000 / fps).collect()
}

/// Images absentes sans cadence déclarée (téléphone, capture d'écran) : la cadence est reconnue malgré
/// elles, chaque marche est dite, et aucune dérive n'est reprochée, ni avant ni après.
#[covers("TIME.BASE.02", "TIME.AV.01")]
#[test]
fn missing_pictures_are_steps_not_a_drift() {
    // Un tirage fixe : 0,2 % d'images, jamais deux de suite.
    let drawn = |i: i64| i % 500 == (i / 500) * 197 % 499;
    let cases = [
        (30, with_holes(3_480, 30, |i| i < 1_800 && i % 15 == 14)),
        (25, with_holes(1_500, 25, |i| i == 1_200 || i == 1_201)),
        (30, with_holes(17_964, 30, drawn)),
    ];
    for (fps, pts) in cases {
        let count = pts.len() as u64;
        let at = |i: i64| pts[usize::try_from(i).unwrap()];
        let first = (1..pts.len()).find(|&i| pts[i] - pts[i - 1] > 90_000 / fps * 3 / 2);
        let seconds = u32::try_from((pts[pts.len() - 1] - 90_000) / 90_000).unwrap();
        let frames = seconds * 1_000 / 24;
        let s = seen(&ts(mux(plain(count, None, at)).audio(frames, 0)));
        let steps = s.faults().iter().all(|&f| f == "tim-cadence-step");
        assert!(steps && !s.faults().is_empty(), "{fps} {:?}", s.faults());
        let found = s.episodes[0].first_idx as usize;
        assert_eq!(Some(found), first, "{fps}");
        assert_eq!(
            s.cadence,
            Some((fps.unsigned_abs(), 1, "recognised".into()))
        );
        // Jugé jusqu'au premier trou seulement, et c'est dit.
        for rule in ["tim-cadence-drift", "tim-av-drift"] {
            assert!(s.judged(rule), "{fps} {rule}");
            assert!(s.whys(rule).contains(&"variable-rate"), "{fps} {rule}");
        }
        assert!(!s.whys("tim-cadence-step").contains(&"variable-rate"));
        for curve in [CurveId::Cadence, CurveId::Av] {
            let stats = s.stats(curve).unwrap();
            assert!(stats.partial, "{fps} {stats:?}");
            assert!(stats.max < MS && stats.min > -MS, "{fps} {stats:?}");
        }
    }
}

/// Le même trou caché parmi des images à PTS estimé : la marche ne se juge pas, la dérive non plus.
#[test]
fn a_hole_among_estimated_pts_ends_the_drift() {
    let pts = with_holes(1_500, 25, |i| i == 1_200 || i == 1_201);
    let mut aus = plain(1_500, None, |i| pts[usize::try_from(i).unwrap()]);
    aus[1_195].stamps = StampFlags::OWN_PES;
    let s = seen(&ts(mux(aus)));
    assert_clean(&s);
    assert!(s.whys("tim-cadence-drift").contains(&"variable-rate"));
}

/// Cadence déclarée fixe : les images absentes décalent bien la suite, et c'est un défaut.
#[test]
fn missing_pictures_drift_from_a_declared_rate() {
    let pts = with_holes(1_500, 25, |i| i == 1_200 || i == 1_201);
    let aus = plain(1_500, Some((25, 1)), |i| pts[usize::try_from(i).unwrap()]);
    let s = seen(&ts(mux(aus)));
    let mut faults = s.faults();
    faults.sort_unstable();
    assert_eq!(faults, ["tim-cadence-drift", "tim-cadence-step"]);
    assert!(s.episodes.iter().all(|e| e.first_idx == 1_200));
}

/// Paquets perdus : l'axe est coupé, rien n'est reproché autour, et la suite se juge.
#[covers("TIME.BASE.02")]
#[test]
fn losses_cut_without_accusing() {
    let whole = mux(plain(1_000, Some((25, 1)), at_25(0))).audio(1_600, 0);
    let s = seen(&ts(whole.drop_packets(2_000..2_020)));
    assert_clean(&s);
    assert!(s.segments.iter().any(|c| c == "loss"), "{:?}", s.segments);
    for rule in ["buf-late", "tim-cadence-step", "tim-av-drift"] {
        assert!(s.judged(rule), "{rule}");
        assert!(s.whys(rule).contains(&"loss"), "{rule} {:?}", s.unjudged);
    }
    assert!(s.unjudged.iter().any(|u| u.why == "loss" && !u.edge));
}

/// Nouvelle base de temps annoncée : un tronçon de plus, aucun défaut.
#[covers("TIME.BASE.02")]
#[test]
fn announced_base_opens_a_segment() {
    let mut aus = plain(600, Some((25, 1)), at_25(0));
    for (i, au) in aus.iter_mut().enumerate().skip(300) {
        au.pts = 9_000_000 + i64::try_from(i - 300).unwrap() * 3_600;
    }
    // La 300e image part au plus tôt 500 ms avant son PTS : après le PCR qui annonce la nouvelle base.
    let packet = u64::try_from(12_600 * MS).unwrap() * RATE / (188 * 8 * 27_000_000);
    let s = seen(&ts(mux(aus).discontinuity_at(packet, 9_000_000 - 54_000)));
    assert_clean(&s);
    assert_eq!(s.segments, ["start", "pcr-discontinuity"]);
    assert!(s.judged("tim-pts-missing"));
}

/// Annonce au milieu d'un GOP, sans que l'horloge change : l'index attend le point d'accès suivant pour
/// ouvrir son segment. Les PTS se suivent : ce n'est pas une rupture de plus.
#[test]
fn index_segment_without_a_jump_is_not_a_break() {
    let aus = plain(600, Some((25, 1)), at_25(0));
    let packet = 1_600;
    let base = slot_tick(RATE, packet) / 300;
    let s = seen(&ts(mux(aus).discontinuity_at(packet, base.unsigned_abs())));
    assert_clean(&s);
    assert_eq!(s.segments, ["start", "pcr-discontinuity"]);
}

/// Nouvelle base dont le paquet d'annonce est perdu : rien n'est reproché, ni la rupture passée sous
/// silence.
#[test]
fn lost_announcement_is_not_a_fault() {
    let mut aus = plain(600, Some((25, 1)), at_25(0));
    for (i, au) in aus.iter_mut().enumerate().skip(300) {
        au.pts = 90_000_000 + i64::try_from(i - 300).unwrap() * 3_600;
    }
    let packet = u64::try_from(12_600 * MS).unwrap() * RATE / (188 * 8 * 27_000_000);
    let whole = mux(aus).discontinuity_at(packet, 90_000_000 - 54_000);
    let s = seen(&ts(whole.drop_packets(packet..packet + 14)));
    assert_clean(&s);
    assert!(!s.segments.contains(&"pcr-discontinuity".into()));
    assert!(s.segments.len() > 1, "{:?}", s.segments);
    assert!(s.judged("buf-late"));
}

/// Paquets de la PMT de `bytes` à partir du paquet `from`, refaits avec un autre PID de PCR.
fn new_pcr_pid(bytes: &mut [u8], from: usize, pid: u16) {
    use ma_ts::testutil::{pmt, psi_packets};
    let table = pmt(1, 1, pid, &[], &[(0x1B, PID, &[])]);
    for p in bytes.chunks_mut(188).skip(from) {
        match u16::from_be_bytes([p[1] & 0x1F, p[2]]) {
            0x1000 => p.copy_from_slice(&psi_packets(0x1000, &table, p[3] & 15)[0]),
            PCR_PID => {
                p[1] = p[1] & 0xE0 | pid.to_be_bytes()[0];
                p[2] = pid.to_be_bytes()[1];
            }
            _ => {}
        }
    }
}

/// Rang du premier paquet de la PMT après la `n`-ième image.
fn table_after(bytes: &[u8], n: usize) -> usize {
    let mut seen = 0;
    let found = bytes.chunks(188).position(|p| {
        let pid = u16::from_be_bytes([p[1] & 0x1F, p[2]]);
        seen += usize::from(pid == PID && p[1] & 0x40 != 0);
        seen > n && pid == 0x1000
    });
    found.unwrap()
}

/// La PMT change le PID du PCR, l'horloge continue : par prudence les instants repartent, mais aucun
/// drapeau n'annonce de discontinuité de décodage, donc aucun PTS n'est exigé.
#[covers("TIME.BASE.02")]
#[test]
fn a_new_pcr_pid_is_not_a_discontinuity() {
    let mut aus = plain(500, Some((25, 1)), at_25(0));
    for au in &mut aus[250..268] {
        au.stamps = StampFlags::OWN_PES;
    }
    let mut bytes = mux(aus).build().0;
    let from = table_after(&bytes, 252);
    new_pcr_pid(&mut bytes, from, 0x1FE);
    let s = seen(&open("t.ts", &bytes));
    assert_clean(&s);
    assert_eq!(s.segments, ["start", "pcr-pid"]);
    assert!(s.judged("buf-late"));
}

/// Plus de changements de PID du PCR que l'index n'en garde : c'est ce qui est dit, pas « les PCR
/// cessent ».
#[test]
fn too_many_pcr_pids_are_said() {
    use ma_ts::testutil::{pmt, psi_packets};
    let mut bytes = mux(plain(300, Some((25, 1)), at_25(0))).build().0;
    let from = table_after(&bytes, 150);
    let tables: Vec<u8> = (0..4_200_u16)
        .flat_map(|i| {
            let version = u8::try_from(i % 31 + 1).unwrap();
            let table = pmt(1, version, 0x1FE + i % 2, &[], &[(0x1B, PID, &[])]);
            psi_packets(0x1000, &table, u8::try_from(i % 16).unwrap()).concat()
        })
        .collect();
    bytes.splice(from * 188..from * 188, tables);
    let s = seen(&open("t.ts", &bytes));
    assert_clean(&s);
    let whys = s.whys("buf-late");
    assert!(whys.contains(&"too-many-segments"), "{whys:?}");
    assert!(!whys.contains(&"after-last-pcr") && !whys.contains(&"pcr-absent"));
}

/// Plus de pertes que l'index n'en note : rien n'est jugé après.
#[test]
fn too_many_losses_are_said() {
    let mut bytes = mux(plain(300, Some((25, 1)), at_25(0))).build().0;
    let from = table_after(&bytes, 150);
    let holes: Vec<u8> = (0..65_600_u32)
        .flat_map(|i| {
            let cc = u8::try_from(2 * i % 16).unwrap();
            ma_ts::testutil::packet(0x300, false, cc, None, &[0; 184])
        })
        .collect();
    bytes.splice(from * 188..from * 188, holes);
    let s = seen(&open("t.ts", &bytes));
    assert_clean(&s);
    for rule in ["buf-late", "tim-cadence-step"] {
        assert!(s.judged(rule));
        assert!(
            s.whys(rule).contains(&"too-many-segments"),
            "{:?}",
            s.unjudged
        );
    }
}

/// Les PCR cessent avant la fin : la suite n'est pas datée, et ce n'est pas un bord normal.
#[test]
fn clock_that_stops_is_not_an_edge() {
    let build = |n| mux(plain(n, Some((25, 1)), at_25(0))).build().0;
    let healthy = seen(&open("t.ts", &build(500)));
    assert_clean(&healthy);
    assert!(healthy.unjudged.iter().all(|u| u.edge), "{healthy:#?}");

    let mut bytes = build(500);
    let half = bytes.len() / 188 / 2;
    for p in bytes.chunks_mut(188).skip(half) {
        if u16::from_be_bytes([p[1] & 0x1F, p[2]]) == ma_testkit::tstd_mux::PCR_PID {
            // Paquet de bourrage.
            (p[1], p[2], p[3]) = (0x1F, 0xFF, 0x10);
        }
    }
    let s = seen(&open("t.ts", &bytes));
    assert_clean(&s);
    let why = |w| {
        s.unjudged
            .iter()
            .find(|u| u.rule == "buf-late" && u.why == w)
    };
    assert!(why("after-last-pcr").unwrap().edge);
    let absent = why("pcr-absent").unwrap();
    assert!(!absent.edge && absent.count > 100, "{absent:?}");
}

/// Capture prise au milieu d'un GOP : un bord normal si le premier point d'accès vient en 10 s au plus.
#[test]
fn a_late_access_point_is_not_an_edge() {
    // Le premier point d'accès est l'image `n`, à 40 ms par image.
    let from = |n: u64| {
        let mut aus = plain(n + 200, Some((25, 1)), at_25(0));
        for (i, au) in (0..).zip(&mut aus) {
            let k = if i < n { 1 + i } else { (i - n) % GOP };
            au.bytes = picture(Some((25, 1)), k, k);
        }
        let s = seen(&ts(mux(aus)));
        assert_clean(&s);
        assert!(s.judged("buf-late"));
        s
    };
    for (n, why, edge) in [(250, "before-access", true), (251, "access-late", false)] {
        let s = from(n);
        let of = s
            .unjudged
            .iter()
            .find(|u| u.rule == "buf-late" && u.why == why);
        let of = of.unwrap_or_else(|| panic!("{n} {:#?}", s.unjudged));
        assert_eq!((of.edge, of.count), (edge, n));
        let other = s.unjudged.iter().filter(|u| u.why != why);
        assert!(other.clone().all(|u| u.why == "after-last-pcr"), "{n}");
    }
}

/// Image arrivée après son DTS ; en mode « trick », la règle est sans objet pour elle seule.
#[covers("TIME.MARGIN.01")]
#[test]
fn late_picture_and_trick_mode() {
    for trick in [false, true] {
        let mut aus = plain(100, Some((25, 1)), at_25(0));
        if trick {
            aus[50].stamps = OWN.with(StampFlags::TRICK);
        }
        // La 50e image part 230 ms trop tard ; les suivantes, à leur tour, un paquet sur deux.
        let places = plan(&aus, |i| match i {
            50..70 => (800 + 40 * 50 + 230 + 15 * (i - 50)) * MS,
            _ => (800 + 40 * i) * MS,
        });
        let s = seen(&ts(mux(aus).place(places)));
        let late: Vec<_> = s.episodes.iter().filter(|e| e.rule == "buf-late").collect();
        assert!(s.judged("buf-late"));
        if trick {
            assert_eq!(late, Vec::<&EpisodeRow>::new());
            // Sa marge n'est pas jugée : elle ne donne pas le minimum.
            let margin = s.stats(CurveId::Margin).unwrap();
            assert!(margin.min >= 0 && margin.partial, "{margin:?}");
        } else {
            assert_eq!((late.len(), late[0].count, late[0].first_idx), (1, 1, 50));
            assert_eq!(late[0].severity, Severity::Error);
            let worst = late[0].worst / MS;
            assert!((-45..-20).contains(&worst), "{worst}");
        }
    }
}

/// Le dernier octet n'est connu qu'au paquet près : une marge négative seulement au bout du paquet n'est
/// pas une faute prouvée.
#[test]
fn margin_within_the_packet_is_not_proven() {
    // Le paquet dure 7,52 ms : le DTS tombe après son 1er octet utile, avant le dernier.
    let aus = plain(100, Some((25, 1)), at_25(0));
    let places = plan(&aus, |i| match i {
        50..70 => (1_000 + 40 * 50 + 15 * (i - 50)) * MS,
        _ => (800 + 40 * i) * MS,
    });
    let s = seen(&ts(mux(aus).place(places)));
    assert!(!s.faults().contains(&"buf-late"), "{:?}", s.episodes);
    assert_eq!(s.whys("buf-late"), ["unknown-byte"]);
}

// ------------------------------------------------------------------ TS sans PCR

/// TS d'une vidéo sans PCR, monté PES par PES à 25 images par seconde.
struct Raw {
    packets: Vec<[u8; 188]>,
    cc: u8,
    psi: u8,
    decode: u64,
}

impl Raw {
    fn new(descriptors: &[u8]) -> Raw {
        let mut r = Raw {
            packets: Vec::new(),
            cc: 0,
            psi: 0,
            decode: 0,
        };
        r.tables(true, descriptors);
        r
    }

    fn tables(&mut self, video: bool, descriptors: &[u8]) {
        use ma_ts::testutil::{pat, pmt, psi_packets};
        let stream = if video {
            (0x1B, PID, descriptors)
        } else {
            (0x06, 0x200, &[][..])
        };
        let table = pmt(1, self.psi, 0x1FFF, &[], &[stream]);
        let pat = pat(1, 0, &[(1, 0x1000)]);
        self.packets.extend(psi_packets(0, &pat, self.psi));
        self.packets.extend(psi_packets(0x1000, &table, self.psi));
        self.psi += 1;
    }

    fn pictures(&mut self, n: u64, stamped: impl Fn(u64) -> bool) {
        use ma_ts::testutil::{pes_bytes, pes_packets};
        for _ in 0..n {
            let i = self.decode;
            self.decode += 1;
            let au = picture(Some((25, 1)), i % 25, i % 25);
            let pts = stamped(i).then_some(90_000 + i * 3_600);
            let pes = pes_bytes(pts, None, &au);
            let new = pes_packets(PID, self.cc, &pes, pes.len());
            self.cc = self.cc.wrapping_add(u8::try_from(new.len()).unwrap()) % 16;
            self.packets.extend(new);
        }
    }

    fn seen(&self) -> Seen {
        seen(&open("t.ts", &self.packets.concat()))
    }
}

/// La PMT cesse de déclarer la vidéo, puis la déclare de nouveau : deux tronçons, rien de reproché.
#[test]
fn pid_removed_then_back() {
    let mut r = Raw::new(&[]);
    r.pictures(100, |_| true);
    r.tables(false, &[]);
    r.pictures(50, |_| true);
    r.tables(true, &[]);
    r.pictures(100, |_| true);
    let s = r.seen();
    assert_clean(&s);
    assert_eq!(s.segments, ["start", "pts-discontinuity"]);
    assert!(s.judged("tim-cadence-step"));
    // Aucun PCR : pas de marge, et la vraie raison.
    assert_eq!(s.stats(CurveId::Margin), Err("pcr-absent"));
}

/// Première image sans PTS : une faute, sauf si le flux annonce des images de 24 heures.
#[test]
fn first_picture_without_pts() {
    let silent = |i| i != 0;
    let mut r = Raw::new(&[]);
    r.pictures(60, silent);
    assert_eq!(r.seen().faults(), ["tim-pts-missing"]);
    // AVC_video_descriptor : AVC_24_hour_picture_flag.
    let mut r = Raw::new(&[0x28, 4, 77, 0, 40, 0x7F]);
    r.pictures(60, silent);
    let s = r.seen();
    assert_clean(&s);
    assert_eq!(s.whys("tim-pts-missing"), ["picture-24h"]);
}

// ------------------------------------------------------------------ MP4 et ES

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

fn mp4(tracks: Vec<TrackSpec>) -> Open {
    open("t.mp4", &build(&spec(tracks)))
}

fn video_track(id: u32) -> TrackSpec {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3_600);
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
        edits: Vec::new(),
        length_size: 4,
    }
}

fn encrypted(inner: SampleEntrySpec) -> SampleEntrySpec {
    SampleEntrySpec::Encrypted {
        inner: Box::new(inner),
        scheme: *b"cenc",
        kid: [5; 16],
    }
}

fn aac_track(id: u32, frames: usize) -> TrackSpec {
    let sample = SampleSpec {
        data: vec![0; 16],
        duration: 1024,
        cts: 0,
        sync: true,
        entry: 1,
    };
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
        samples: vec![sample; frames],
        edits: Vec::new(),
        length_size: 0,
    }
}

#[covers("TIME.MARGIN.01", "TIME.AV.01")]
#[test]
fn mp4_has_no_margin() {
    let media = mp4(vec![video_track(1), aac_track(2, 600)]);
    let s = analysed(media.media.as_ref(), 1, None, 40);
    assert_eq!(s.stats(CurveId::Margin), Err("no-arrival"));
    let cadence = s.stats(CurveId::Cadence).unwrap();
    assert_eq!((cadence.min, cadence.max), (0, 0));
    let av = s.stats(CurveId::Av).unwrap();
    assert_eq!((av.min, av.max), (0, 0));
    assert_eq!(s.audio, Some(2));
    assert_clean(&s);
    // Sans PES, les règles d'horodatage sont sans objet.
    let ids: Vec<_> = s.rules.iter().map(|r| r.rule.as_str()).collect();
    let gaps = ["tim-av-drift", "tim-cadence-drift", "tim-cadence-step"];
    assert_eq!(ids, gaps);
}

/// MP4 à 44,1 kHz : des trames plus courtes, justes en 90 kHz, parmi des trames arrondies. Aucune dérive, et
/// tout se juge.
#[covers("TIME.AV.01")]
#[test]
fn mp4_audio_of_mixed_durations() {
    let mut audio = aac_track(2, 600);
    audio.timescale = 44_100;
    for i in [0, 1, 300] {
        audio.samples[i].duration = 441;
    }
    let media = mp4(vec![video_track(1), audio]);
    let s = analysed(media.media.as_ref(), 1, None, 40);
    assert_clean(&s);
    let av = s.stats(CurveId::Av).unwrap();
    assert_eq!((av.min, av.max, av.partial), (0, 0, false));
    assert!(s.whys("tim-av-drift").is_empty(), "{:?}", s.unjudged);
}

/// Trame audio de durée inconnue : la suite du tronçon ne se juge pas, et n'invente aucun écart.
#[covers("TIME.AV.01")]
#[test]
fn audio_of_unknown_duration_is_not_judged() {
    let mut audio = aac_track(2, 600);
    audio.samples[100].duration = 0;
    let media = mp4(vec![video_track(1), audio]);
    let s = analysed(media.media.as_ref(), 1, None, 40);
    assert_clean(&s);
    assert!(s.judged("tim-av-drift"));
    assert_eq!(s.whys("tim-av-drift"), ["unknown-duration"]);
}

/// Vidéo chiffrée : la durée affichée de ses images est inconnue, leurs écarts sont déduits des PTS, donc
/// jamais jugés.
#[covers("TIME.BASE.02", "TIME.AV.01")]
#[test]
fn deduced_points_are_not_judged() {
    let mut video = video_track(1);
    let entry = video.entries.remove(0);
    video.entries.push(encrypted(entry));
    let media = mp4(vec![video, aac_track(2, 600)]);
    let s = analysed(media.media.as_ref(), 1, None, 40);
    assert_clean(&s);
    for rule in ["tim-cadence-drift", "tim-cadence-step", "tim-av-drift"] {
        assert_eq!(s.whys(rule), ["unknown-duration"], "{rule}");
        let u = s.unjudged.iter().find(|u| u.rule == rule).unwrap();
        assert!(!u.edge && u.count > 50, "{u:?}");
    }
}

/// fMP4 dont un fragment manque : l'axe est coupé, le trou n'est pas une marche de cadence.
#[covers("TIME.BASE.02")]
#[test]
fn missing_fragment_cuts_without_accusing() {
    let mut track = video_track(1);
    let once = track.samples.clone();
    track.samples = [&once[..], &once, &once].concat();
    let spec = Mp4Spec {
        layout: Layout::Fragmented {
            samples_per_fragment: u32::try_from(once.len()).unwrap(),
            sidx: false,
            styp: None,
            tfdt: true,
            one_track_per_fragment: true,
            defaults_in: DefaultsIn::Trun,
        },
        ..spec(vec![track])
    };
    let mut bytes = build(&spec);
    shift_tfdt(&mut bytes, 2, 360_000);
    let s = analysed(open("t.mp4", &bytes).media.as_ref(), 1, None, 40);
    assert_eq!(s.segments, ["start", "loss"]);
    assert_clean(&s);
    assert_eq!(s.whys("tim-cadence-step"), ["loss"]);
    assert!(s.judged("tim-cadence-step"));
}

#[covers("TIME.BASE.02")]
#[test]
fn es_has_no_drift() {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let media = open("t.h264", &es);
    let video = media.media.videos()[0].id;
    let s = analysed(media.media.as_ref(), video, None, 40);
    for id in [CurveId::Margin, CurveId::Cadence, CurveId::Av] {
        assert_eq!(s.stats(id), Err("no-timestamps"));
    }
    assert!(s.rules.is_empty() && s.unjudged.is_empty() && s.episodes.is_empty());
}

#[covers("TIME.AV.01")]
#[test]
fn audio_choice() {
    let media = mp4(vec![video_track(1), aac_track(2, 600), aac_track(3, 600)]);
    let audio = |wanted| {
        let s = analysed(media.media.as_ref(), 1, wanted, 40);
        let av = s.stats(CurveId::Av).map(|_| ()).map_err(str::to_owned);
        (s.audio, av)
    };
    assert_eq!(audio(None), (Some(2), Ok(())));
    assert_eq!(audio(Some(3)), (Some(3), Ok(())));
    // La vidéo n'est pas une piste audio.
    assert_eq!(audio(Some(1)), (None, Err("no-audio".into())));

    let media = ts(mux(plain(200, Some((25, 1)), at_25(0))).audio(300, 0));
    assert_eq!(seen(&media).audio, Some(u32::from(AUDIO_PID)));
}

// ------------------------------------------------------------------ analyses

#[test]
fn rerun_replaces_previous_and_keeps_the_other_video() {
    let media = mp4(vec![video_track(1), video_track(2)]);
    let m = media.media.as_ref();
    let store = m.store();
    let (one, two) = (analysed(m, 1, None, 40), analysed(m, 2, None, 40));
    assert_eq!(store.curve_infos(one.run, 1).unwrap(), one.infos);
    let again = analysed(m, 1, None, 20);
    assert_ne!(again.run, one.run);
    assert_eq!(store.curve_infos(one.run, 1).unwrap(), []);
    assert_eq!(store.curve_infos(two.run, 2).unwrap(), two.infos);
    assert_eq!(store.current_track_run(RunKind::Timing, 1), Some(again.run));
}

/// Fichier en mémoire qui compte les octets lus.
struct Counted {
    data: Vec<u8>,
    read: AtomicU64,
    /// Le contrôle du fichier attend qu'on l'arrête, comme sur un serveur muet.
    slow: AtomicBool,
    checks: AtomicUsize,
}

impl Counted {
    fn new(data: Vec<u8>) -> Arc<Counted> {
        Arc::new(Counted {
            data,
            read: AtomicU64::new(0),
            slow: AtomicBool::new(false),
            checks: AtomicUsize::new(0),
        })
    }
}

impl std::fmt::Debug for Counted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Counted")
    }
}

impl ReadAt for Counted {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let from = usize::try_from(offset).unwrap().min(self.data.len());
        let n = buf.len().min(self.data.len() - from);
        buf[..n].copy_from_slice(&self.data[from..from + n]);
        self.read.fetch_add(n as u64, Ordering::SeqCst);
        Ok(n)
    }
}

impl SourceImpl for Counted {
    fn check_unchanged(&self) -> Result<(), IoError> {
        Ok(())
    }

    fn check_unchanged_until(&self, stop: &AtomicBool) -> Result<(), IoError> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        let t0 = Instant::now();
        while self.slow.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(5) {
            if stop.load(Ordering::SeqCst) {
                return Err(std::io::Error::other("arrêt").into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Remote
    }
}

struct Served(Arc<Counted>);

impl Resolver for Served {
    fn open(&self, _: &Location) -> Result<Source, IoError> {
        Ok(Source::Http(Arc::clone(&self.0) as Arc<dyn SourceImpl>))
    }
}

#[test]
fn no_file_read() {
    let video = plain(300, Some((25, 1)), at_25(0));
    let (data, _) = mux(video).audio(500, 0).build();
    let file = Counted::new(data);
    let media = open_with(Path::new("t.ts"), Arc::new(Served(Arc::clone(&file))));
    let before = file.read.load(Ordering::SeqCst);
    assert!(before > 0);
    let s = analysed(media.as_ref(), VIDEO, None, 40);
    assert!(s.stats(CurveId::Av).is_ok());
    assert_eq!(file.read.load(Ordering::SeqCst), before);
}

/// L'arrêt est consulté sans cesse, dans tous les parcours, et rien n'est rendu comme complet.
#[test]
fn cancel_under_500ms() {
    let aus = plain(15_000, Some((25, 1)), at_25(0));
    let media = ts(mux(aus).audio(24_000, 0));
    let timing = media.media.timing_analysis().unwrap();
    let asked = AtomicUsize::new(0);
    let last = std::sync::Mutex::new((Instant::now(), Duration::ZERO));
    let run = |stop_at: usize| {
        asked.store(0, Ordering::SeqCst);
        last.lock().unwrap().0 = Instant::now();
        let cancel = || {
            let mut last = last.lock().unwrap();
            last.1 = last.1.max(last.0.elapsed());
            last.0 = Instant::now();
            asked.fetch_add(1, Ordering::SeqCst) + 1 >= stop_at
        };
        timing.run(VIDEO, None, at(40), &cancel).unwrap();
        status(media.media.as_ref(), VIDEO)
    };
    assert_eq!(run(usize::MAX), RunStatus::Complete);
    let total = asked.load(Ordering::SeqCst);
    assert!(total > 20, "{total}");
    for stop_at in [1, total / 4, total / 2, total] {
        assert_eq!(run(stop_at), RunStatus::Cancelled, "{stop_at}/{total}");
        assert_eq!(asked.load(Ordering::SeqCst), stop_at);
    }
    let longest = last.lock().unwrap().1;
    assert!(longest < Duration::from_millis(500), "{longest:?}");
    assert!(timing.failure(VIDEO).is_none());
}

/// Serveur muet pendant le contrôle final : l'annulation, puis le remplacement, n'attendent pas sa réponse.
#[test]
fn slow_final_check_is_interrupted() {
    let (data, _) = mux(plain(300, Some((25, 1)), at_25(0))).build();
    let file = Counted::new(data);
    let media = open_with(Path::new("t.ts"), Arc::new(Served(Arc::clone(&file))));
    let timing = media.timing_analysis().unwrap();
    file.slow.store(true, Ordering::SeqCst);
    let checks = || file.checks.load(Ordering::SeqCst);

    let before = checks();
    let asked = std::cell::Cell::new(None);
    let cancel = || {
        let now = checks() > before;
        if now && asked.get().is_none() {
            asked.set(Some(Instant::now()));
        }
        now
    };
    timing.run(VIDEO, None, at(40), &cancel).unwrap();
    assert_eq!(status(media.as_ref(), VIDEO), RunStatus::Cancelled);
    let waited = asked.get().unwrap().elapsed();
    assert!(waited < Duration::from_millis(500), "{waited:?}");

    let before = checks();
    std::thread::scope(|s| {
        let first = s.spawn(|| {
            timing.run(VIDEO, None, at(40), &|| false).unwrap();
            Instant::now()
        });
        while checks() == before {
            std::thread::sleep(Duration::from_millis(1));
        }
        let t0 = Instant::now();
        timing
            .run(VIDEO, None, at(20), &|| {
                t0.elapsed() > Duration::from_secs(1)
            })
            .unwrap();
        let waited = first.join().unwrap().saturating_duration_since(t0);
        assert!(waited < Duration::from_millis(500), "{waited:?}");
    });

    // Un panique pendant l'attente ne la prolonge pas non plus.
    let before = checks();
    let t0 = Instant::now();
    let cancel = || {
        assert!(checks() == before, "essai");
        false
    };
    timing.run(VIDEO, None, at(40), &cancel).unwrap();
    assert_eq!(status(media.as_ref(), VIDEO), RunStatus::Failed);
    assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
}

#[test]
fn panic_ends_as_failed() {
    let media = ts(mux(plain(100, Some((25, 1)), at_25(0))));
    let m = media.media.as_ref();
    let timing = m.timing_analysis().unwrap();
    timing
        .run(VIDEO, None, at(40), &|| panic!("essai"))
        .unwrap();
    assert_eq!(status(m, VIDEO), RunStatus::Failed);
    let failure = timing.failure(VIDEO);
    assert!(matches!(failure, Some(CheckError::Panicked)), "{failure:?}");
    // La suivante repart de rien.
    assert_clean(&seen(&media));
    assert!(timing.failure(VIDEO).is_none());
    // Vidéo inconnue : un échec dit, pas une analyse vide.
    timing.run(0x1ABC, None, at(40), &|| false).unwrap();
    assert_eq!(status(m, 0x1ABC), RunStatus::Failed);
}

#[test]
fn closed_media_refuses() {
    let media = ts(mux(plain(100, Some((25, 1)), at_25(0))));
    let timing = media.media.timing_analysis().unwrap();
    media.media.close();
    assert!(timing.run(VIDEO, None, at(40), &|| false).is_err());
}

// ------------------------------------------------------------------ corpus

/// Aucun flux sain du corpus n'est accusé.
#[test]
fn clean_corpus_is_not_accused() {
    let (mut wrong, mut count) = (Vec::new(), 0);
    for e in all() {
        let kind = Path::new(&e.file).extension().and_then(|x| x.to_str());
        if !e.clean || e.big || !matches!(kind, Some("ts" | "mp4" | "mov" | "h264" | "hevc")) {
            continue;
        }
        let media = open_with(&corpus_file(&e.name), Arc::new(FsResolver));
        for v in media.videos() {
            let s = analysed(media.as_ref(), v.id, None, 40);
            let bad: Vec<_> = s
                .episodes
                .iter()
                .map(|e| (&e.rule, e.first_idx, e.worst / MS, e.count))
                .collect();
            if !bad.is_empty() {
                wrong.push(format!("{} {} : {bad:?}", e.name, v.id));
            }
            count += 1;
        }
        media.close();
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(count >= 20, "{count}");
}

/// Gros fichiers sains : aucun n'est accusé à tort, et durée de chaque analyse. `cargo nextest run --release -p
/// ma-open --test timing --run-ignored only --no-capture`.
#[test]
#[ignore = "mesure"]
fn big_clean_files_are_not_accused() {
    let mut wrong = Vec::new();
    for e in all().iter().filter(|e| e.clean && e.big) {
        let Some(path) = corpus_file_if_present(&e.name) else {
            println!("{} : absent", e.name);
            continue;
        };
        let media = open_with(&path, Arc::new(FsResolver));
        for v in media.videos() {
            let t = Instant::now();
            let s = analysed(media.as_ref(), v.id, None, 40);
            let (took, faults) = (t.elapsed(), s.faults());
            println!(
                "{} {} : {took:?}, {faults:?}, {:?}",
                e.name, v.id, s.cadence
            );
            // Fichiers bouclés : deux images de même PTS à chaque raccord. Le constat est juste.
            let looped = ["ts_cbr25_loop", "mp4_long"].contains(&&*e.name);
            if !faults.iter().all(|&f| looped && f == "tim-cadence-step") {
                wrong.push((e.name.clone(), v.id));
            }
        }
        media.close();
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Une image montrée seule a la marge de la courbe, partout : bords, perte, changement d'horloge.
#[covers("TIME.MARGIN.01")]
#[test]
fn one_picture_has_the_margin_of_the_curve() {
    let every_200 = |i: i64| 90_000 + i * 18_000 + (i / 100) * 90_000_000;
    let aus = plain(200, None, every_200);
    let packet = u64::try_from(20_600 * MS).unwrap() * RATE / (188 * 8 * 27_000_000);
    let whole = mux(aus).discontinuity_at(packet, 90_000_000 + 20 * 90_000 - 54_000);
    let media = ts(whole.drop_packets(900..930));
    let s = seen(&media);
    assert!(s.segments.len() >= 3, "{:?}", s.segments);

    let mut curve = std::collections::HashMap::new();
    let all = (AxisTime(0), s.end);
    let store = media.media.store();
    store
        .curve_scan(s.run, VIDEO, CurveId::Margin, all, &mut |c| {
            assert_eq!(c.min, c.max, "une image par tranche");
            curve.insert(c.first_idx, (c.min, c.judged));
        })
        .unwrap();
    let timing = media.media.timing_analysis().unwrap();
    let (mut dated, mut judged) = (0, 0);
    let count = u32::try_from(200 - 1).unwrap();
    for idx in 0..count - 2 {
        let Some(p) = timing.picture_times(VIDEO, idx, &|| false).unwrap() else {
            panic!("image {idx}");
        };
        assert_eq!(p.margin, curve.get(&idx).map(|c| c.0), "{idx} {p:?}");
        assert_eq!(
            p.why.is_none(),
            curve.get(&idx).is_some_and(|c| c.1),
            "{idx} {p:?}"
        );
        assert!(p.size > 0 && p.pes.is_some() && p.dts_derived, "{p:?}");
        assert_eq!(p.dts, p.pts);
        if let Some(margin) = p.margin {
            let (first, last) = (p.arrival_first.unwrap(), p.arrival_last.unwrap());
            assert_eq!(p.dts.unwrap() - last, margin);
            assert!((0..10 * MS).contains(&(last - first)), "{idx} {p:?}");
            dated += 1;
        }
        judged += u32::from(p.why.is_none());
    }
    assert!(dated > 190 && judged > 180, "{dated} {judged}");
    assert_eq!(
        timing.picture_times(VIDEO, 10_000, &|| false).unwrap(),
        None
    );
    assert_eq!(timing.picture_times(0x1ABC, 0, &|| false).unwrap(), None);
}

/// Sans PTS ni DTS, aucune valeur n'est inventée.
#[test]
fn a_picture_without_stamps_says_so() {
    let mut aus = plain(100, Some((25, 1)), at_25(0));
    aus[50].stamps = StampFlags::OWN_PES;
    let media = ts(mux(aus));
    let timing = media.media.timing_analysis().unwrap();
    let p = timing.picture_times(VIDEO, 50, &|| false).unwrap().unwrap();
    assert_eq!((p.pts, p.dts, p.margin), (None, None, None));
    assert_eq!(p.why, Some(UnjudgedWhy::NoStamp));
    assert!(p.arrival_last.is_some());
}

/// Images dont un message dit que le PTS manque, par règle.
fn missing_pts(media: &Open) -> Vec<(String, Option<u32>)> {
    let store = media.media.store();
    store.flush().unwrap();
    let all = MessageFilter::default();
    let list = store.messages(&all, PageFrom::Start, 100).unwrap();
    list.into_iter()
        .filter(|m| ["ts-au-no-pts", "tim-pts-missing", "tim-dts-without-pts"].contains(&&*m.id))
        .map(|m| (m.id, m.decode_idx))
        .collect()
}

/// Un PTS manquant est dit une fois : par la règle quand il est exigé, par l'index ailleurs.
#[covers("TIME.STAMP.01")]
#[test]
fn a_missing_pts_is_said_once() {
    let mut aus = plain(100, Some((25, 1)), at_25(0));
    aus[0].stamps = StampFlags::OWN_PES;
    aus[30].stamps = StampFlags::OWN_PES;
    aus[60].stamps = StampFlags::OWN_PES.with(StampFlags::FORBIDDEN);
    let media = ts(mux(aus));
    let index = |i| ("ts-au-no-pts".to_owned(), Some(i));
    let all = [index(0), index(30), index(60)];
    assert_eq!(missing_pts(&media), all);

    seen(&media);
    let rule = |id: &str, i| (id.to_owned(), Some(i));
    let once = [
        index(30),
        rule("tim-pts-missing", 0),
        rule("tim-dts-without-pts", 60),
    ];
    assert_eq!(missing_pts(&media), once);

    // Règles coupées : l'index garde les siens.
    let timing = media.media.timing_analysis().unwrap();
    let cut = TimingOptions {
        families: Families {
            timing: false,
            buffer: true,
        },
        ..at(40)
    };
    timing.run(VIDEO, None, cut, &|| false).unwrap();
    assert_eq!(missing_pts(&media), all);
}

/// Pistes à comparer : celles du programme, la première est celle par défaut.
#[test]
fn audio_tracks_start_with_the_default() {
    let media = ts(mux(plain(100, Some((25, 1)), at_25(0))).audio(200, 0));
    let timing = media.media.timing_analysis().unwrap();
    assert_eq!(timing.audio_tracks(VIDEO).unwrap(), [u32::from(AUDIO_PID)]);
    assert_eq!(seen(&media).audio, Some(AUDIO_PID.into()));
    assert_eq!(timing.audio_tracks(0x1ABC).unwrap(), Vec::<u32>::new());
}
