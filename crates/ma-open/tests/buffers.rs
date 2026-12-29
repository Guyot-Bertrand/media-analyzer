//! Analyse des buffers (M8f) : TS, MP4 et ES ouverts par le registre, courbes et règles relues en base.

use std::cell::Cell;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_core::{AxisTime, Codec, Integrity, LostWhy, Param, Severity};
use ma_io::{IoError, Locality, ReadAt, Source, SourceImpl};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{NetResolver, VariantRef, open_manifest};
use ma_open::{
    CheckError, Families, FsResolver, Launch, Location, MediaFile, OpenOptions, Registry, Resolver,
    VariantInput,
};
use ma_store::{
    CurveId, CurveInfoRow, CurveLimit, CurveStats, EpisodeRow, MessageFilter, PageFrom, ReadLane,
    RuleResultRow, RuleUnjudgedRow, RunId, RunKind, RunStatus, StoreOptions, StoredMessage,
    Workspace,
};
use ma_testkit::bmff::{Layout, Mp4Spec, SampleEntrySpec, TrackSpec, build, es_samples};
use ma_testkit::cut::cut_before;
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::{Fault, TestServer};
use ma_testkit::tstd_mux::{PCR_PID, PMT_PID, TestAu, TstdMux, VIDEO_PID};
use ma_testkit::{corpus_file, corpus_file_if_present};
use ma_trace::covers;

#[path = "common/made.rs"]
mod made;
use made::*;

const CPB: CurveId = CurveId::Cpb {
    vcl: false,
    index: 0,
};
const TSTD: [CurveId; 3] = [CurveId::Tb, CurveId::Mb, CurveId::Eb];
const SECOND: i64 = 27_000_000;

/// Résultats d'une analyse.
#[derive(Debug)]
struct Seen {
    run: RunId,
    infos: Vec<CurveInfoRow>,
    episodes: Vec<EpisodeRow>,
    rules: Vec<RuleResultRow>,
    unjudged: Vec<RuleUnjudgedRow>,
}

/// Bilan d'une règle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Green,
    Fault,
    /// Rien n'est jugé, ou pas tout.
    Partial,
}

impl Seen {
    fn stats(&self, id: CurveId) -> Result<CurveStats, &str> {
        let info = self.infos.iter().find(|i| i.curve == id);
        let info = info.unwrap_or_else(|| panic!("{id:?} : {:#?}", self.infos));
        info.stats.as_ref().map(|s| *s).map_err(String::as_str)
    }

    fn limit(&self, id: CurveId) -> CurveLimit {
        let info = self.infos.iter().find(|i| i.curve == id).expect("courbe");
        info.limit.expect("taille")
    }

    /// Règles en défaut, une entrée par épisode.
    fn faults(&self) -> Vec<&str> {
        let faults = self.episodes.iter().filter(|e| e.rule != "buf-unjudged");
        faults.map(|e| e.rule.as_str()).collect()
    }

    fn whys(&self, rule: &str) -> Vec<&str> {
        let of = self.unjudged.iter().filter(|u| u.rule == rule);
        of.map(|u| u.why.as_str()).collect()
    }

    fn verdict(&self, rule: &str) -> Verdict {
        let judged = self.rules.iter().find(|r| r.rule == rule);
        let holes = self.unjudged.iter().any(|u| u.rule == rule && !u.edge);
        match judged {
            Some(r) if r.episodes > 0 => Verdict::Fault,
            Some(r) if r.judged && !holes => Verdict::Green,
            _ => Verdict::Partial,
        }
    }
}

fn status(media: &dyn MediaFile, video: u32) -> RunStatus {
    let info = media
        .store()
        .track_run_info_on(ReadLane::Query, RunKind::Buffers, video);
    info.unwrap().unwrap().status
}

fn results(media: &dyn MediaFile, video: u32, run: RunId) -> Seen {
    let store = media.store();
    let (rules, unjudged) = store.rule_results(run, video).unwrap();
    Seen {
        run,
        infos: store.curve_infos(run, video).unwrap(),
        episodes: store.episodes(run, video).unwrap(),
        rules,
        unjudged,
    }
}

fn analysed(media: &dyn MediaFile, video: u32) -> Seen {
    let buffers = media.buffers_analysis().unwrap();
    let run = buffers
        .run(video, Families::default(), &|| false, &|_| {})
        .unwrap();
    let failure = buffers.failure(video);
    assert_eq!(status(media, video), RunStatus::Complete, "{failure:?}");
    results(media, video, run)
}

// ------------------------------------------------------------------ modèles

fn corpus(name: &str) -> (Box<dyn MediaFile>, Seen) {
    let media = open_with(&corpus_file(name), Arc::new(FsResolver));
    let seen = analysed(media.as_ref(), media.videos()[0].id);
    (media, seen)
}

/// Messages de l'analyse, hors de ceux de l'index.
fn messages(media: &dyn MediaFile) -> Vec<StoredMessage> {
    let store = media.store();
    store.flush().unwrap();
    let all = store
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap();
    let ours = |m: &StoredMessage| {
        ["buf-", "tim-hrd-", "vid-pass-"]
            .iter()
            .any(|p| m.id.starts_with(p))
    };
    all.into_iter().filter(ours).collect()
}

fn param<'a>(m: &'a StoredMessage, name: &str) -> &'a Param {
    let found = m.params.iter().find(|(n, _)| n == name);
    &found.unwrap_or_else(|| panic!("{name} : {m:?}")).1
}

/// Un TS a le T-STD de son codec, et ce que son HRD ou son VBV déclare ; une faute construite sort une
/// fois, avec un message à l'image fautive.
#[test]
#[covers("BUF.PASS.01")]
fn ts_models_by_codec() {
    for (name, own, other) in [
        ("h264_hrd_cbr", &[CPB, CurveId::Dpb][..], CurveId::Vbv),
        ("hevc_hrd_vbr", &[CPB, CurveId::Dpb], CurveId::Vbv),
        ("mpeg2_vbv_cbr", &[CurveId::Vbv], CurveId::Dpb),
    ] {
        let (_media, s) = corpus(name);
        assert_eq!(s.faults(), [""; 0], "{name}");
        for id in TSTD.iter().chain(own) {
            assert!(s.stats(*id).is_ok(), "{name} {id:?}");
        }
        assert!(s.stats(CurveId::Eb).unwrap().max > 0);
        for absent in [other, CurveId::CpbEstimated] {
            assert!(s.infos.iter().all(|i| i.curve != absent), "{name}");
        }
        for rule in ["buf-tb-overflow", "buf-mb-overflow", "buf-eb-underflow"] {
            assert_eq!(s.verdict(rule), Verdict::Green, "{name} {rule}");
        }
    }
    for (name, rule, image) in [
        ("h264_cpb_quarter", "buf-cpb-overflow", 0),
        ("h264_dpb_output_wrong", "tim-hrd-output", 30),
        ("mpeg2_vbv_under", "buf-vbv-underflow", 14),
    ] {
        let (media, s) = corpus(name);
        assert_eq!(s.verdict(rule), Verdict::Fault, "{name}");
        let of: Vec<_> = s.episodes.iter().filter(|e| e.rule == rule).collect();
        assert_eq!((of.len(), of[0].first_idx), (1, image), "{name}");
        let said = messages(media.as_ref());
        let said: Vec<_> = said.iter().filter(|m| m.id == rule).collect();
        assert_eq!((said.len(), said[0].decode_idx), (1, Some(image)));
        assert_eq!(said[0].severity, Severity::Error);
        assert!(said[0].offset.is_some());
    }
}

/// MP4 d'une vidéo H.264, `duration` en 90 kHz par image.
fn mp4(es: &[u8], duration: u32) -> Open {
    let (config, samples) = es_samples(es, Codec::H264, 4, duration);
    let track = TrackSpec {
        track_id: 1,
        handler: *b"vide",
        timescale: 90_000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Avc {
            config,
            width: 640,
            height: 360,
        }],
        samples,
        edits: Vec::new(),
        length_size: 4,
    };
    let spec = Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks: vec![track],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    };
    open("t.mp4", &build(&spec))
}

/// NAL de bourrage de `n` octets.
fn filler(n: usize) -> Vec<u8> {
    let mut nal = vec![0, 0, 0, 1, 0x0C];
    nal.resize(n - 1, 0xFF);
    nal.push(0x80);
    nal
}

/// MP4 : le HRD déclaré s'il y en a un, sinon un CPB estimé d'après le niveau, qui n'accuse jamais.
#[test]
#[covers("BUF.PASS.01", "BUF.EST.01")]
fn mp4_hrd_and_estimated() {
    let (_media, s) = corpus("h264_hrd_cbr_mp4");
    assert_eq!(s.faults(), [""; 0]);
    assert!(s.stats(CPB).is_ok() && s.stats(CurveId::Dpb).is_ok());
    assert!(s.infos.iter().all(|i| i.curve != CurveId::CpbEstimated));
    for id in TSTD {
        assert_eq!(s.stats(id), Err("no-arrival"));
    }
    // Tailles d'origine inconnues : dit, donc pas de vert.
    assert_eq!(s.whys("buf-cpb-overflow"), ["unknown-size"]);
    assert_eq!(s.verdict("buf-cpb-overflow"), Verdict::Partial);

    // High 4.0 sans HRD : 30 Mb/s et 37,5 Mbit.
    let mut es = std::fs::read(corpus_file("h264_two_sequences")).unwrap();
    let sps: Vec<_> = (0..es.len() - 20)
        .filter(|&i| es[i..].starts_with(&[0, 0, 1, 0x67]))
        .collect();
    let other = sps
        .iter()
        .find(|&&i| es[i..i + 20] != es[sps[0]..sps[0] + 20]);
    // La seconde séquence seule, depuis son délimiteur.
    es.drain(..other.unwrap() - 7);
    assert_eq!(es[11..14], [100, 0, 40], "{:x?}", &es[..16]);
    let media = mp4(&es, 1_800);
    let s = analysed(media.media.as_ref(), 1);
    assert_eq!(s.stats(CPB), Err("no-hrd"));
    assert_eq!(s.stats(CurveId::CpbEstimated).unwrap().max, 37_500_000 / 8);
    let limit = s.limit(CurveId::CpbEstimated);
    assert_eq!((limit.least, limit.most), (37_500_000 / 8, 37_500_000 / 8));
    let assumed = limit.assumed.expect("hypothèses");
    assert_eq!((assumed.rate, assumed.size), (30_000_000, 37_500_000));
    assert!(!assumed.declared && !assumed.varies && assumed.start_delay == SECOND);
    assert_eq!(s.limit(CurveId::Dpb).assumed, None);
    assert_eq!(s.verdict("buf-estimated-underflow"), Verdict::Green);
    let ids: Vec<_> = messages(media.media.as_ref())
        .iter()
        .map(|m| m.id.clone())
        .collect();
    assert_eq!(ids, ["buf-no-hrd"]);

    // La dernière image plus grosse que ce CPB : une information, avec les hypothèses.
    let media = mp4(&[es, filler(5_000_000)].concat(), 1_800);
    let s = analysed(media.media.as_ref(), 1);
    assert_eq!(s.faults(), ["buf-estimated-underflow"]);
    let said = messages(media.media.as_ref());
    let m = said.iter().find(|m| m.id == "buf-estimated-underflow");
    let m = m.unwrap();
    assert_eq!(m.severity, Severity::Info);
    assert_eq!(param(m, "rate"), &Param::UInt(30_000_000));
    assert_eq!(param(m, "size"), &Param::UInt(37_500_000));
    assert_eq!(param(m, "source"), &Param::Text("level".into()));
}

/// ES : ce que le flux déclare (VBV), sinon l'estimation ; les images suivent la cadence déclarée.
#[test]
#[covers("BUF.PASS.01", "BUF.EST.01")]
fn es_declared_and_estimated() {
    let (_media, s) = corpus("es_mpeg2");
    assert_eq!(s.faults(), [""; 0]);
    assert!(s.stats(CurveId::Vbv).is_ok());
    for (name, level, rate) in [("es_h264", 21_000_000, 25), ("es_hevc", 13_200_000, 50)] {
        let (media, s) = corpus(name);
        assert_eq!(s.faults(), [""; 0], "{name}");
        let max = s.stats(CurveId::CpbEstimated).unwrap().max;
        assert_eq!(max, level / 8, "{name}");
        assert_eq!(s.stats(CPB), Err("no-hrd"), "{name}");
        let segments = media.store().curve_segments(s.run, 0).unwrap();
        let count = media.source(0).unwrap().len();
        let length = i64::from(count) * SECOND / rate;
        assert_eq!((segments.len(), segments[0].end.0), (1, length), "{name}");
    }
}

/// Une heure d'images minuscules, et une grosse : le creux de cette seule image se voit à l'échelle du
/// fichier entier.
#[test]
#[covers("BUF.CURVE.01")]
fn single_picture_dip_visible() {
    let mut es: Vec<u8> = Vec::new();
    for i in 0..90_000 {
        es.extend(picture(Some((25, 1)), i % GOP, i % GOP));
        if i == 40_000 {
            es.extend(filler(1_000_000));
        }
    }
    let media = mp4(&es, 3_600);
    let store = media.media.store();
    let s = analysed(media.media.as_ref(), 1);
    // Main 4.0 : 30 Mbit au plus, au débit de 24 Mb/s.
    let stats = s.stats(CurveId::CpbEstimated).unwrap();
    assert_eq!(stats.max, 30_000_000 / 8);
    let hour = AxisTime(3_600 * SECOND);
    let id = CurveId::CpbEstimated;
    let points = store.curve(s.run, 1, id, AxisTime(0), hour, 1_000).unwrap();
    assert!(points.len() <= 1_000, "{}", points.len());
    // Hors du remplissage du début.
    let low: Vec<_> = points[2..]
        .iter()
        .filter(|p| !p.is_empty() && p.min < stats.max - 900_000)
        .collect();
    assert_eq!(low.len(), 1, "{low:?}");
    let at = 1_600 * SECOND;
    assert!((low[0].t - at).abs() < 10 * SECOND);
    let dip = store
        .curve(
            s.run,
            1,
            id,
            AxisTime(at - SECOND),
            AxisTime(at + SECOND),
            100,
        )
        .unwrap();
    assert_eq!(dip.iter().map(|p| p.min).min(), Some(low[0].min));
}

// ------------------------------------------------------------------ coupures

/// Images perdues : les modèles repartent au point d'accès suivant, rien n'est reproché, rien n'est vert.
#[test]
#[covers("BUF.PASS.01")]
fn loss_restarts_models() {
    let clean = analysed(
        ts(mux(plain(500, Some((25, 1)), at_25(0)))).media.as_ref(),
        VIDEO,
    );
    assert_eq!(clean.faults(), [""; 0]);
    assert_eq!(clean.verdict("buf-dpb-overflow"), Verdict::Green);
    assert_eq!(clean.verdict("buf-eb-underflow"), Verdict::Green);
    // Une image toutes les 40 ms, un paquet toutes les 7,52 ms : quelques images vers la 230e.
    let cut = mux(plain(500, Some((25, 1)), at_25(0))).drop_packets(1_270..1_300);
    let s = analysed(ts(cut).media.as_ref(), VIDEO);
    assert_eq!(s.faults(), [""; 0]);
    for rule in ["buf-dpb-overflow", "buf-eb-underflow"] {
        assert_eq!(s.verdict(rule), Verdict::Partial, "{rule}");
        let of = s
            .unjudged
            .iter()
            .find(|u| u.rule == rule && u.why == "loss");
        // Jusqu'à l'IDR suivante, une toutes les 100 images.
        assert!((1..100).contains(&of.unwrap().count), "{:?}", s.unjudged);
    }
    assert!(
        s.rules
            .iter()
            .any(|r| r.rule == "buf-eb-underflow" && r.judged)
    );
}

/// Paquets d'une seconde image de 3 Ko : au niveau 4.0, TB se vide ; au niveau 1, il déborde.
#[test]
#[covers("BUF.PASS.01")]
fn parameters_change_mid_stream() {
    let made = |second: u8| {
        let mut aus = plain(400, Some((25, 1)), at_25(0));
        for (i, au) in aus.iter_mut().enumerate() {
            if i >= 200 {
                let at = au.bytes.windows(4).position(|w| w == [0x67, 0x4D, 0, 40]);
                if let Some(at) = at {
                    au.bytes[at + 3] = second;
                }
            }
            if i == 50 || i == 250 {
                au.bytes.extend(filler(3_000));
            }
        }
        analysed(ts(mux(aus)).media.as_ref(), VIDEO)
    };
    let same = made(40);
    assert_eq!(same.faults(), [""; 0]);
    assert_eq!(same.verdict("buf-tb-overflow"), Verdict::Green);
    let lower = made(10);
    let tb: Vec<_> = lower
        .episodes
        .iter()
        .filter(|e| e.rule == "buf-tb-overflow")
        .collect();
    assert_eq!(tb.len(), 1, "{:?}", lower.episodes);
    assert_eq!(tb[0].first_idx, 250);
}

/// La PMT cesse de déclarer la vidéo, puis la déclare de nouveau : rien n'est reproché.
#[test]
#[covers("BUF.PASS.01")]
fn pid_removed_then_back() {
    use ma_ts::testutil::{pmt, psi_packets};
    let (mut bytes, _) = mux(plain(750, Some((25, 1)), at_25(0))).build();
    let count = bytes.len() / 188;
    let (from, to) = (count / 3, count / 2);
    for (n, p) in bytes.as_chunks_mut::<188>().0.iter_mut().enumerate() {
        let pid = u16::from_be_bytes([p[1], p[2]]) & 0x1FFF;
        if pid != PMT_PID || n < from {
            continue;
        }
        let gone = n < to;
        let stream = if gone {
            (0x06, 0x200, &[][..])
        } else {
            (0x1B, VIDEO_PID, &[][..])
        };
        let table = pmt(1, 2 - u8::from(gone), 0x1FF, &[], &[stream]);
        *p = psi_packets(PMT_PID, &table, p[3] & 15)[0];
    }
    let media = open("t.ts", &bytes);
    let s = analysed(media.media.as_ref(), VIDEO);
    assert_eq!(s.faults(), [""; 0]);
    let seen = media.media.source(VIDEO).unwrap().len();
    assert!((400..700).contains(&seen), "{seen}");
    for rule in ["buf-dpb-overflow", "buf-eb-underflow"] {
        assert!(s.rules.iter().any(|r| r.rule == rule && r.judged), "{rule}");
        assert_eq!(s.verdict(rule), Verdict::Partial, "{rule}");
    }
}

/// Piste chiffrée : aucun modèle, une seule cause dite, rien de vert.
#[test]
#[covers("BUF.PASS.01")]
fn encrypted_not_judged() {
    let (media, s) = corpus("mp4_cenc");
    assert_eq!((s.faults(), s.rules.len()), (Vec::new(), 0));
    assert_eq!(s.stats(CurveId::Dpb), Err("encrypted"));
    assert_eq!(s.stats(CurveId::CpbEstimated), Err("encrypted"));
    assert_eq!(s.whys("buf-dpb-overflow"), ["encrypted"]);
    let said = messages(media.as_ref());
    let ids: Vec<_> = said.iter().map(|m| &*m.id).collect();
    assert_eq!(ids, ["buf-unjudged"]);
    assert_eq!(param(&said[0], "reason"), &Param::Text("encrypted".into()));
}

/// Ce qui n'est pas jugé a une ligne par règle, avec son compte, et un message qui dit la cause.
#[test]
#[covers("BUF.PASS.01")]
fn unjudged_listed() {
    // Plusieurs images par PES : celles d'après la première n'ont pas d'horodatage.
    let (media, s) = corpus("h264_720p_pes_grouped");
    let of = s
        .unjudged
        .iter()
        .find(|u| u.rule == "buf-eb-underflow" && u.why == "no-stamp");
    let of = of.unwrap_or_else(|| panic!("{:#?}", s.unjudged));
    assert!(!of.edge && of.count == 50, "{of:?}");
    assert_eq!(s.verdict("buf-eb-underflow"), Verdict::Partial);
    let said = messages(media.as_ref());
    let whys: Vec<_> = said
        .iter()
        .filter(|m| m.id == "buf-unjudged")
        .map(|m| param(m, "reason"))
        .collect();
    assert!(whys.contains(&&Param::Text("no-stamp".into())), "{whys:?}");
    // Paquets perdus au milieu d'une image : elle est abîmée, les suivantes attendent un point d'accès.
    let (_media, s) = corpus("tr_cc");
    assert_eq!(s.faults(), [""; 0]);
    let mut whys = s.whys("buf-dpb-overflow");
    whys.sort_unstable();
    assert_eq!(whys, ["damaged", "loss"]);
}

/// Capture ordinaire : prise au milieu d'un GOP, et coupée au milieu de sa dernière image. Ses bords ne sont
/// pas jugés, le reste l'est, et tout est conforme.
#[test]
#[covers("BUF.PASS.01")]
fn a_capture_cut_at_both_ends_stays_green() {
    let mut unread = 0;
    for (name, rules) in [
        (
            "h264_hrd_cbr",
            &["buf-cpb-overflow", "buf-dpb-overflow"][..],
        ),
        ("hevc_hrd_vbr", &["buf-cpb-overflow", "buf-dpb-overflow"]),
        ("mpeg2_vbv_cbr", &["buf-vbv-overflow", "buf-vbv-underflow"]),
    ] {
        let bytes = std::fs::read(corpus_file(name)).unwrap();
        let count = bytes.len() / 188;
        let pid = |n: usize| u16::from_be_bytes([bytes[n * 188 + 1], bytes[n * 188 + 2]]) & 0x1FFF;
        let last = (0..count).rev().find(|&n| pid(n) == VIDEO_PID).unwrap();
        for from in [count / 7, count / 5] {
            // Coupe brute : si une image commence avant la PMT, elle n'est pas lue, et ce n'est plus un bord.
            // Elle seule empêche « conforme », et le reste est jugé.
            let raw = open("raw.ts", &bytes[from * 188..last * 188]);
            let s = analysed(raw.media.as_ref(), VIDEO);
            assert_eq!(s.faults(), [""; 0], "{name} {from}");
            let head = raw.media.frame_info(VIDEO, 0).unwrap().unwrap().integrity;
            let before = matches!(head, Integrity::StartLost(l) if l.why == LostWhy::BeforePmt);
            unread += u32::from(before);
            let want: &[_] = if before { &[("before-pmt", 1)] } else { &[] };
            for rule in rules.iter().chain(&["buf-tb-overflow", "buf-eb-underflow"]) {
                let real = (s.unjudged.iter()).filter(|u| u.rule == *rule && !u.edge);
                let real: Vec<_> = real.map(|u| (u.why.as_str(), u.count)).collect();
                assert_eq!(real, want, "{name} {from} {rule}");
                let judged = s.rules.iter().find(|r| r.rule == *rule);
                assert!(judged.is_some_and(|r| r.judged), "{name} {from} {rule}");
            }

            let cut = cut_before(&bytes[..last * 188], from as u64);
            let media = open("t.ts", &cut);
            let s = analysed(media.media.as_ref(), VIDEO);
            assert_eq!(s.faults(), [""; 0], "{name} {from}");
            for rule in rules.iter().chain(&["buf-tb-overflow", "buf-eb-underflow"]) {
                assert_eq!(
                    s.verdict(rule),
                    Verdict::Green,
                    "{name} {from} {rule} {:#?}",
                    s.unjudged
                );
            }
        }
    }
    assert!(
        unread > 0,
        "aucune coupe brute dans une image d'avant la PMT"
    );
}

/// VBV sans `vbv_delay` (0xFFFF) pris en route : la courbe ne montre pas un buffer supposé plein. Elle commence où
/// l'export donne son premier niveau ; si aucun ne l'est jamais, elle manque, et dit pourquoi.
#[test]
#[covers("VBV.MODEL.01", "BUF.CURVE.01")]
fn an_assumed_vbv_level_is_not_drawn() {
    let (media, s) = corpus("mpeg2_vbv_vbr");
    let m = media.as_ref();
    let video = m.videos()[0].id;
    let (tx, rx) = std::sync::mpsc::sync_channel(4);
    let removals: Vec<_> = std::thread::scope(|scope| {
        let got = scope.spawn(|| rx.into_iter().flatten().collect());
        let whole = (AxisTime(0), AxisTime(i64::MAX));
        let buffers = m.buffers_analysis().unwrap();
        let ids = [CurveId::Vbv];
        let done = buffers.removals(s.run, video, &ids, whole, &|| false, tx);
        done.unwrap();
        got.join().unwrap()
    });
    let known = removals.iter().position(|r| r.levels[0].is_some()).unwrap();
    assert!((2..100).contains(&known), "{known}");
    let end = m.store().curve_end(s.run, video, CurveId::Vbv).unwrap();
    let end = end.unwrap();
    let points = (m.store()).curve(s.run, video, CurveId::Vbv, AxisTime(0), end, 4_000);
    let points = points.unwrap();
    let first = points.iter().find(|p| !p.is_empty()).unwrap();
    assert_eq!(first.first_idx as usize, known);
    let shown: Vec<_> = removals.iter().filter_map(|r| r.levels[0]).collect();
    let most = s.stats(CurveId::Vbv).unwrap().max;
    assert_eq!(i64::try_from(*shown.iter().max().unwrap()), Ok(most));

    // Coupé avant : le contenu n'est jamais connu. Un assèchement que ce doute cacherait n'est pas « conforme ».
    let bytes = std::fs::read(corpus_file("mpeg2_vbv_vbr")).unwrap();
    let packets = bytes.len() / 188;
    let short = &bytes[..packets * known / removals.len() / 2 * 188];
    let media = open("t.ts", short);
    let s = analysed(media.media.as_ref(), VIDEO);
    assert_eq!(s.stats(CurveId::Vbv), Err("unknown-fill"));
    assert_eq!(s.faults(), [""; 0]);
    for rule in ["buf-vbv-underflow", "buf-vbv-overflow", "buf-vbv-rate"] {
        assert_eq!(s.verdict(rule), Verdict::Partial, "{rule}");
        assert!(s.whys(rule).contains(&"unknown-fill"), "{:?}", s.unjudged);
    }
    let said = messages(media.media.as_ref());
    let whys: Vec<_> = said
        .iter()
        .filter(|m| m.id == "buf-unjudged")
        .map(|m| param(m, "reason"))
        .collect();
    assert!(
        whys.contains(&&Param::Text("unknown-fill".into())),
        "{whys:?}"
    );

    // Pris en route, même s'il finit par être connu : le début reste en doute.
    let media = open("t.ts", &bytes[packets / 5 * 188..]);
    let s = analysed(media.media.as_ref(), VIDEO);
    assert!(s.stats(CurveId::Vbv).is_ok());
    assert_eq!(s.verdict("buf-vbv-underflow"), Verdict::Partial);
}

/// Une seule image au contenu inconnu ne cache pas la vraie cause : les autres sont illisibles, et la courbe absente
/// le dit.
#[test]
#[covers("BUF.CURVE.01")]
fn an_absent_vbv_curve_says_its_main_cause() {
    let bytes = std::fs::read(corpus_file("mpeg2_vbv_vbr")).unwrap();
    let media = open("t.ts", &bytes);
    let source = media.media.source(VIDEO).unwrap();
    let mut aus: Vec<TestAu> = (0..12)
        .map(|i| {
            let mut bytes = Vec::new();
            source.read_au(i, &mut bytes).unwrap();
            TestAu {
                bytes,
                pts: 90_000 + i64::from(i) * 3_600,
                dts: None,
                stamps: OWN,
            }
        })
        .collect();
    // Extension de codage de l'image (type 8) effacée : l'en-tête ne se lit plus.
    for au in &mut aus[1..] {
        while let Some(at) = au
            .bytes
            .windows(5)
            .position(|w| w[..4] == [0, 0, 1, 0xB5] && w[4] >> 4 == 8)
        {
            au.bytes[at + 3] = 0xB2;
        }
    }
    let made = ts(TstdMux::constant(RATE).video(Codec::Mpeg2, aus));
    let s = analysed(made.media.as_ref(), VIDEO);
    let whys = s.whys("buf-vbv-underflow");
    assert!(whys.contains(&"unreadable"), "{:?}", s.unjudged);
    assert_eq!(s.stats(CurveId::Vbv), Err("unreadable"), "{:?}", s.unjudged);
}

/// Image I MPEG-2 seule dans sa séquence, dans un paquet.
fn still() -> Vec<u8> {
    let es = std::fs::read(corpus_file("es_mpeg2")).unwrap();
    let slice = es.windows(4).position(|w| w == [0, 0, 1, 1]).unwrap();
    es[..slice + 24].to_vec()
}

/// `n` images fixes MPEG-2, une toutes les `every` ms, reçues `early` ms avant leur décodage. `flag` :
/// `still_picture_flag` du descripteur, s'il y en a un.
fn stills(n: i64, every: i64, early: i64, flag: Option<u8>) -> Seen {
    use ma_ts::testutil::{pmt, psi_packets};
    let unit = still();
    let aus: Vec<_> = (0..n)
        .map(|i| TestAu {
            bytes: unit.clone(),
            pts: 90 * (early + 1_000 + i * every),
            dts: None,
            stamps: OWN,
        })
        .collect();
    let plan = plan(&aus, |i| 27_000 * (1_000 + i * every));
    let made = TstdMux::constant(RATE).video(Codec::Mpeg2, aus).place(plan);
    let (mut bytes, _) = made.build();
    if let Some(flag) = flag {
        // Profil principal, niveau principal ; 25 images par seconde.
        let info = [0x02, 3, 0x18 | flag, 0x48, 0x5F];
        let table = pmt(1, 0, PCR_PID, &[], &[(0x02, VIDEO_PID, &info)]);
        for p in bytes.as_chunks_mut::<188>().0 {
            if u16::from_be_bytes([p[1], p[2]]) & 0x1FFF == PMT_PID {
                *p = psi_packets(PMT_PID, &table, p[3] & 15)[0];
            }
        }
    }
    let media = open("t.ts", &bytes);
    let s = analysed(media.media.as_ref(), VIDEO);
    let said = messages(media.media.as_ref());
    let maybe = Param::Text("maybe-still".into());
    let told = said
        .iter()
        .any(|m| m.id == "buf-unjudged" && *param(m, "reason") == maybe);
    let left = s.whys("buf-delay").contains(&"maybe-still");
    assert_eq!(told, left, "{said:#?}");
    s
}

/// Une image fixe peut rester 60 s dans les buffers (H.222.0 §2.4.2.7) : le descripteur le dit, ou l'image est
/// seule dans sa séquence, et son séjour entre 1 et 60 s ne se juge pas. Les autres règles la jugent.
#[test]
#[covers("BUF.PASS.01", "TSTD.DELAY.01")]
fn still_pictures_may_stay_sixty_seconds() {
    let said = stills(6, 5_000, 4_900, Some(1));
    assert_eq!(said.faults(), [""; 0]);
    assert_eq!(said.verdict("buf-delay"), Verdict::Green);
    // Sans descripteur, ou `still_picture_flag` à 0 : elles restent permises.
    for flag in [None, Some(0)] {
        let s = stills(6, 5_000, 4_900, flag);
        assert_eq!(s.faults(), [""; 0], "{flag:?}");
        assert_eq!(s.verdict("buf-delay"), Verdict::Partial, "{flag:?}");
        assert_eq!(s.whys("buf-delay"), ["maybe-still"], "{flag:?}");
        for rule in ["buf-tb-overflow", "buf-mb-not-empty", "buf-eb-underflow"] {
            assert_eq!(s.verdict(rule), Verdict::Green, "{flag:?} {rule}");
        }
    }
    // Reçue moins d'une seconde avant : conforme, fixe ou non.
    let soon = stills(6, 5_000, 900, None);
    assert_eq!(soon.verdict("buf-delay"), Verdict::Green);
    // Plus de 60 s : trop, même pour une image fixe.
    for flag in [None, Some(1)] {
        let long = stills(6, 5_000, 61_000, flag);
        assert_eq!(long.faults(), ["buf-delay"; 6], "{flag:?}");
    }
    // Une image par période n'est pas fixe ; la dernière du flux, peut-être.
    let moving = stills(100, 40, 1_500, None);
    assert_eq!(moving.faults(), ["buf-delay"]);
    let of = moving.unjudged.iter().find(|u| u.rule == "buf-delay");
    assert_eq!(of.unwrap().count, 1);
}

/// Segment qui commence au milieu d'une image, après une discontinuité déclarée : les paquets sautés jusqu'à
/// la suivante ne sont pas des octets d'en-tête PES, et rien n'est reproché.
#[test]
#[covers("BUF.PASS.01")]
fn skipped_packets_are_not_pes_header() {
    let mut aus = plain(200, Some((25, 1)), at_25(0));
    aus[60].bytes.extend(filler(60_000));
    let made = TstdMux::constant(5_000_000).video(Codec::H264, aus);
    let (bytes, _) = made.build();
    let starts = |p: &[u8; 188]| {
        let pid = u16::from_be_bytes([p[1], p[2]]) & 0x1FFF;
        pid == VIDEO_PID && p[1] & 0x40 != 0
    };
    let packets = bytes.as_chunks::<188>().0.iter().enumerate();
    let big = packets.filter(|p| starts(p.1)).nth(60).unwrap().0 * 188;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), &bytes[..big]).unwrap();
    std::fs::write(dir.path().join("b.ts"), &bytes[big + 188..]).unwrap();
    let list = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXTINF:2.4,\na.ts\n\
                #EXT-X-DISCONTINUITY\n#EXTINF:5.6,\nb.ts\n#EXT-X-ENDLIST\n";
    let path = dir.path().join("m.m3u8");
    std::fs::write(&path, list).unwrap();
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = open_hls(&Location::File(path), Arc::new(FsResolver), &ws);
    let s = analysed(media.as_ref(), media.videos()[0].id);
    assert_eq!(s.faults(), [""; 0]);
}

/// Vidéo de TS entièrement embrouillée : la raison est dite, et rien n'est vert.
#[test]
#[covers("BUF.PASS.01")]
fn scrambled_ts_says_encrypted() {
    for (name, codec) in [
        ("h264_hrd_cbr", CurveId::Dpb),
        ("mpeg2_vbv_cbr", CurveId::Vbv),
    ] {
        let mut bytes = std::fs::read(corpus_file(name)).unwrap();
        for p in bytes.as_chunks_mut::<188>().0 {
            if u16::from_be_bytes([p[1], p[2]]) & 0x1FFF == VIDEO_PID {
                p[3] |= 0x80;
            }
        }
        let media = open("t.ts", &bytes);
        let s = analysed(media.media.as_ref(), VIDEO);
        assert_eq!((s.faults(), s.rules.len()), (Vec::new(), 0));
        for id in TSTD.iter().chain(&[codec]) {
            assert_eq!(s.stats(*id), Err("encrypted"), "{name} {id:?}");
        }
        for rule in ["buf-tb-overflow", "buf-eb-underflow", "buf-delay"] {
            assert_eq!(s.whys(rule), ["encrypted"], "{name} {rule}");
        }
        let said = messages(media.media.as_ref());
        let ids: Vec<_> = said.iter().map(|m| (&*m.id, m.decode_idx)).collect();
        assert_eq!(ids, [("buf-unjudged", None)], "{name}");
        assert_eq!(param(&said[0], "reason"), &Param::Text("encrypted".into()));
    }
}

// ------------------------------------------------------------------ paires de champs, attentes longues

/// Niveaux exacts de `id`, de `from` à `to`.
fn fine(m: &dyn MediaFile, run: RunId, id: CurveId, (from, to): (i64, i64)) -> Vec<(i64, u64)> {
    let video = m.videos()[0].id;
    let a = m.buffers_analysis().unwrap();
    let got = a.fine(run, video, AxisTime(from), AxisTime(to), &|| false);
    let curves = got.unwrap().curves;
    let found = curves.into_iter().find(|c| c.0 == id);
    found.unwrap_or_else(|| panic!("{id:?}")).1
}

const PAIRS: HrdStream = HrdStream {
    pairs: true,
    fixed: true,
    tick: 1,
    cpbs: (1, 0),
    initial: 44_550,
    bytes: 6_000,
    gop: 25,
    step: 2,
};

/// Paires de champs, HRD annoncé valable pour le T-STD : le second champ entre dans EB une trame après le
/// premier. Rien n'est en faute, et le HRD date chaque champ, même sans cadence fixe.
#[test]
#[covers("BUF.CLEAN.01")]
fn field_pairs_follow_one_clock() {
    use ma_ts::testutil::{pmt, psi_packets};
    // `AVC_timing_and_HRD_descriptor` : hrd_management_valid_flag.
    let table = pmt(
        1,
        0,
        PCR_PID,
        &[],
        &[(0x1B, VIDEO_PID, &[42, 2, 0xFE, 0x1F])],
    );
    for fixed in [true, false] {
        let stream = HrdStream { fixed, ..PAIRS };
        let aus = stream.aus((0, 100), 90_000);
        let mut bytes = TstdMux::constant(4_600_000)
            .video(Codec::H264, aus)
            .build()
            .0;
        for p in bytes.as_chunks_mut::<188>().0 {
            if u16::from_be_bytes([p[1], p[2]]) & 0x1FFF == PMT_PID {
                *p = psi_packets(PMT_PID, &table, p[3] & 15)[0];
            }
        }
        let media = open("t.ts", &bytes);
        let m = media.media.as_ref();
        let s = analysed(m, VIDEO);
        assert_eq!(s.faults(), Vec::<&str>::new(), "{fixed} {:#?}", s.episodes);
        for r in &s.rules {
            assert!(
                !s.whys(&r.rule).contains(&"second-field"),
                "{} {:#?}",
                r.rule,
                s.unjudged
            );
        }
        // Une image retirée toutes les 20 ms.
        let points = fine(m, s.run, CPB, (SECOND, SECOND * 3 / 2));
        assert!(points.is_sorted_by_key(|p| p.0), "{points:?}");
        let falls = points.windows(2).filter(|w| w[1].1 < w[0].1);
        let at: Vec<i64> = falls.map(|w| w[1].0).collect();
        assert!(at.len() > 20, "{at:?}");
        let field = SECOND / 50;
        assert!(
            at.windows(2).all(|w| (w[1] - w[0]).abs_diff(field) <= 2),
            "{at:?}"
        );
    }
}

/// Attente initiale plus longue que la fenêtre : le CPB n'a encore rien dit quand le DPB l'a déjà dépassée.
/// Les niveaux du début comptent quand même les images à venir.
#[test]
#[covers("BUF.CURVE.01")]
fn the_first_window_waits_for_a_slow_cpb() {
    let stream = HrdStream {
        pairs: false,
        initial: 40_000,
        bytes: 8_000,
        ..PAIRS
    };
    let es: Vec<u8> = stream.images(0, 100).concat();
    for media in [open("t.264", &es), mp4(&es, 3_600)] {
        let m = media.media.as_ref();
        let video = m.videos()[0].id;
        let s = analysed(m, video);
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        let all: Vec<_> = std::thread::scope(|scope| {
            let got = scope.spawn(|| rx.into_iter().flatten().collect());
            let a = m.buffers_analysis().unwrap();
            let of = (AxisTime(0), AxisTime(i64::MAX));
            a.removals(s.run, video, &[CPB], of, &|| false, tx).unwrap();
            got.join().unwrap()
        });
        let mut known = 0;
        let points = fine(m, s.run, CPB, (0, SECOND / 5));
        for r in all.iter().filter(|r| r.mark.t <= SECOND / 5) {
            let at = points.iter().find(|p| p.0 == r.mark.t).expect("retrait");
            assert_eq!(Some(at.1), r.levels[0], "{:?}", r.mark);
            known += 1;
        }
        assert!(known >= 5, "{known}");
    }
}

/// Attente initiale plus longue que ce qui se lit après une fenêtre : des images jamais lues sont déjà dans le
/// CPB. Ses niveaux n'ont alors aucun point exact, plutôt que des points trop bas.
#[test]
#[covers("BUF.CURVE.01")]
fn a_wait_longer_than_the_reading_gives_no_exact_level() {
    let stream = HrdStream {
        pairs: false,
        initial: 15 * 90_000,
        bytes: 2_000,
        ..PAIRS
    };
    let es: Vec<u8> = stream.images(0, 600).concat();
    let media = mp4(&es, 3_600);
    let m = media.media.as_ref();
    let video = m.videos()[0].id;
    let s = analysed(m, video);
    let a = m.buffers_analysis().unwrap();
    let removals = |to: i64| -> Vec<_> {
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        std::thread::scope(|scope| {
            let got = scope.spawn(|| rx.into_iter().flatten().collect());
            let of = (AxisTime(0), AxisTime(to));
            a.removals(s.run, video, &[CPB], of, &|| false, tx).unwrap();
            got.join().unwrap()
        })
    };
    let fine = |from: i64| {
        let to = AxisTime(from + SECOND / 5);
        a.fine(s.run, video, AxisTime(from), to, &|| false).unwrap()
    };
    let early = fine(0);
    assert!(early.curves.iter().all(|c| c.0 != CPB), "{early:#?}");
    assert_eq!(early.unsure, [CPB]);
    assert!(early.pictures.len() >= 5);
    // De même du remplissage à chaque retrait : inconnu, jamais trop bas.
    let part = removals(SECOND / 5);
    assert!(!part.is_empty() && part.iter().all(|r| r.levels[0].is_none()));
    // Assez près de la fin, tout est lu.
    let late = fine(20 * SECOND);
    assert_eq!(late.unsure, []);
    let points = &late.curves.iter().find(|c| c.0 == CPB).unwrap().1;
    let all = removals(i64::MAX);
    let (lo, hi) = (20 * SECOND, 20 * SECOND + SECOND / 5);
    let mut known = 0;
    for r in all.iter().filter(|r| (lo..=hi).contains(&r.mark.t)) {
        let at = points.iter().find(|p| p.0 == r.mark.t).expect("retrait");
        assert_eq!(Some(at.1), r.levels[0], "{:?}", r.mark);
        known += 1;
    }
    assert!(known >= 5, "{known}");
}

// ------------------------------------------------------------------ entrées hostiles

/// 64 CPB dont aucun ne se vide : les points de reprise trop gros ne sont pas refaits à chaque image.
#[test]
#[covers("BUF.ROBUST.01")]
fn endless_waits_stay_cheap() {
    let stream = HrdStream {
        pairs: false,
        fixed: true,
        tick: 25,
        cpbs: (32, 32),
        initial: u32::MAX,
        bytes: 60,
        gop: 1 << 20,
        step: 2,
    };
    let es: Vec<u8> = stream.images(0, 6_000).concat();
    let media = open("t.264", &es);
    let m = media.media.as_ref();
    let t0 = Instant::now();
    analysed(m, m.videos()[0].id);
    assert!(t0.elapsed() < Duration::from_secs(30), "{:?}", t0.elapsed());
}

/// SPS dont le HRD NAL a `rate` et `size` en valeurs codées, et les échelles les plus grandes.
fn hostile_sps(rate: u32, size: u32) -> Vec<u8> {
    let mut w = ma_bits::BitWriter::new();
    w.u(24, 0x4D_00_28);
    w.ue(0);
    w.ue(0);
    w.ue(0);
    w.ue(2);
    w.ue(1);
    w.u(1, 0);
    w.ue(7);
    w.ue(7);
    w.u(4, 0b1101); // une image par trame, inférence directe, pas de rognage, VUI
    w.u(4, 0);
    w.u(1, 1);
    w.u(32, 1);
    w.u(32, 50);
    w.u(1, 1);
    w.u(1, 1); // HRD NAL
    w.ue(0);
    w.u(4, 15);
    w.u(4, 15);
    w.ue(rate);
    w.ue(size);
    w.u(1, 1);
    w.u(5, 31);
    w.u(5, 31);
    w.u(5, 31);
    w.u(5, 0);
    w.u(4, 0); // HRD VCL, faible délai, pic_struct, restriction
    let mut v = vec![0, 0, 0, 1, 0x67];
    v.extend(ma_bits::escape(&w.finish()));
    v
}

/// HRD démesurés, PCR et octets tirés au sort : l'analyse finit, sans panique, avec des résultats bornés.
#[test]
#[covers("BUF.ROBUST.01")]
fn hostile_hrd_and_pcr() {
    let ends = |bytes: &[u8]| {
        let media = open("t.ts", bytes);
        let m = media.media.as_ref();
        let t0 = Instant::now();
        for v in m.videos() {
            let buffers = m.buffers_analysis().unwrap();
            let run = buffers
                .run(v.id, Families::default(), &|| false, &|_| {})
                .unwrap();
            let failure = buffers.failure(v.id);
            assert!(!matches!(failure, Some(CheckError::Panicked)));
            let s = results(m, v.id, run);
            assert!(s.episodes.len() < 50_000, "{}", s.episodes.len());
            let fine = buffers.fine(run, v.id, AxisTime(SECOND), AxisTime(2 * SECOND), &|| false);
            assert!(!format!("{fine:?}").contains("erreur interne"), "{fine:?}");
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "{:?}", t0.elapsed());
    };
    let most = u32::MAX - 1;
    for (rate, size) in [(most, most), (0, most), (most, 0), (0, 0)] {
        let mut aus = plain(200, None, at_25(0));
        for au in aus.iter_mut().step_by(usize::try_from(GOP).unwrap()) {
            au.bytes = [hostile_sps(rate, size), au.bytes[6..].to_vec()].concat();
        }
        ends(&mux(aus).build().0);
    }
    for name in ["h264_hrd_cbr", "hevc_hrd_vbr", "mpeg2_vbv_vbr"] {
        let clean = std::fs::read(corpus_file(name)).unwrap();
        for seed in 1..=12_u64 {
            let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut draw = |n: usize| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                usize::try_from(x % n as u64).unwrap()
            };
            let mut bytes = clean.clone();
            for _ in 0..60 {
                // L'en-tête du paquet, son champ d'adaptation, le début de sa charge.
                let at = draw(bytes.len() / 188) * 188 + 1 + draw(60);
                bytes[at] = u8::try_from(draw(256)).unwrap();
            }
            ends(&bytes);
        }
    }
}

/// Les courbes d'une analyse comptent dans l'espace de travail, et leur taille est bornée.
#[test]
#[covers("BUF.CURVE.01")]
fn curves_counted_in_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.ts");
    let (bytes, _) = mux(plain(15_000, Some((25, 1)), at_25(0))).build();
    std::fs::write(&path, bytes).unwrap();
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp_opts(OpenOptions {
        syntax: Launch::OnDemand,
        ..OpenOptions::default()
    })
    .open(
        Location::File(path),
        Arc::new(FsResolver),
        &ws,
        StoreOptions::default(),
    )
    .unwrap();
    wait_indexed(media.as_ref());
    media.store().flush().unwrap();
    let before = ws.open_bytes();
    let s = analysed(media.as_ref(), VIDEO);
    assert!(s.stats(CurveId::Eb).is_ok());
    let grown = ws.open_bytes().saturating_sub(before);
    // Dix minutes : quatre courbes, et un point de reprise toutes les dix secondes.
    assert!((100_000..8_000_000).contains(&grown), "{grown}");
}

/// Une sous-famille coupée n'a ni message, ni bilan, ni épisode ; courbes et tailles restent.
#[test]
#[covers("BUF.PASS.01")]
fn a_family_off_keeps_curves() {
    let media = ts(mux(plain(600, Some((25, 1)), at_25(0))));
    let m = media.media.as_ref();
    let all = analysed(m, VIDEO);
    assert!(all.rules.iter().any(|r| r.rule == "buf-eb-underflow"));
    let off = Families {
        timing: true,
        buffer: false,
    };
    let buffers = m.buffers_analysis().unwrap();
    let run = buffers.run(VIDEO, off, &|| false, &|_| {}).unwrap();
    let s = results(m, VIDEO, run);
    let of = |r: &str| r.starts_with("buf-");
    assert!(!s.rules.iter().any(|r| of(&r.rule)), "{:?}", s.rules);
    assert!(!s.unjudged.iter().any(|u| of(&u.rule)), "{:?}", s.unjudged);
    assert_eq!((s.faults().len(), messages(m).len()), (0, 0));
    assert_eq!(s.infos, all.infos);
    assert!(s.limit(CurveId::Eb).most >= s.stats(CurveId::Eb).unwrap().max);
}

// ------------------------------------------------------------------ arrêt, fichier, réseau

/// Annulée à mi-chemin : la courbe déjà faite reste, l'analyse est `Cancelled`, et rien n'est jugé.
#[test]
#[covers("BUF.PASS.01")]
fn partial_kept_after_cancel() {
    let media = ts(mux(plain(30_000, Some((25, 1)), at_25(0))));
    let m = media.media.as_ref();
    let buffers = m.buffers_analysis().unwrap();
    let half = Cell::new(false);
    let shown = Cell::new(0.0_f32);
    let run = buffers
        .run(VIDEO, Families::default(), &|| half.get(), &|part| {
            assert!(part >= shown.get(), "{part}");
            shown.set(part);
            half.set(part > 0.3);
        })
        .unwrap();
    assert_eq!(status(m, VIDEO), RunStatus::Cancelled);
    assert!(buffers.failure(VIDEO).is_none());
    let s = results(m, VIDEO, run);
    assert_eq!(
        (s.rules.len(), s.unjudged.len(), s.episodes.len()),
        (0, 0, 0)
    );
    let end = m
        .store()
        .curve_end(run, VIDEO, CurveId::Eb)
        .unwrap()
        .unwrap();
    assert!((60 * SECOND..1_200 * SECOND).contains(&end.0), "{end:?}");
    // L'axe et les étendues de la partie faite, pour l'afficher.
    assert!(s.stats(CurveId::Eb).unwrap().max > 0);
    assert_eq!(m.store().curve_segments(run, VIDEO).unwrap().len(), 1);
    let live = m
        .store()
        .curve_live(run, VIDEO, CurveId::Eb, (AxisTime(0), end), 100)
        .unwrap();
    assert!(live.iter().any(|p| !p.is_empty() && p.max > 0));
    assert_eq!(messages(m).len(), 0);
    // Relancée, elle va au bout.
    let s = analysed(m, VIDEO);
    assert_eq!(s.verdict("buf-eb-underflow"), Verdict::Green);
    assert!(s.stats(CurveId::Eb).is_ok());
}

/// Arrêt en moins de 500 ms, même au milieu d'une image énorme que MB, plein, suit octet par octet.
#[test]
#[covers("BUF.PASS.01")]
fn cancel_under_500ms() {
    let long = plain(15_000, Some((25, 1)), at_25(0));
    let mut huge = plain(20, Some((25, 1)), at_25(0));
    for au in &mut huge {
        if let Some(at) = au.bytes.windows(4).position(|w| w == [0x67, 0x4D, 0, 40]) {
            au.bytes[at + 3] = 10;
        }
    }
    huge[3].bytes.extend(filler(4_000_000));
    let huge = TstdMux::constant(80_000_000).video(Codec::H264, huge);
    for made in [mux(long), huge] {
        let media = ts(made);
        let m = media.media.as_ref();
        let buffers = m.buffers_analysis().unwrap();
        for wait in [0, 30, 150, 400] {
            let t0 = Instant::now();
            let asked = Cell::new(None);
            let cancel = || {
                let now = t0.elapsed() >= Duration::from_millis(wait);
                if now && asked.get().is_none() {
                    asked.set(Some(Instant::now()));
                }
                now
            };
            buffers
                .run(VIDEO, Families::default(), &cancel, &|_| {})
                .unwrap();
            let Some(asked) = asked.get() else {
                // Finie avant : rien à arrêter.
                assert!(wait >= 150 && status(m, VIDEO) == RunStatus::Complete);
                continue;
            };
            let took = asked.elapsed();
            assert_eq!(status(m, VIDEO), RunStatus::Cancelled, "{wait}");
            assert!(took < Duration::from_millis(500), "{wait} : {took:?}");
        }
        // Une fenêtre fine s'arrête de même.
        let t0 = Instant::now();
        let run = buffers
            .run(VIDEO, Families::default(), &|| true, &|_| {})
            .unwrap();
        let fine = buffers.fine(run, VIDEO, AxisTime(0), AxisTime(SECOND), &|| {
            t0.elapsed() > Duration::from_millis(5)
        });
        assert!(t0.elapsed() < Duration::from_millis(500), "{fine:?}");
    }
}

/// Contenu réécrit après l'index, de même taille ou plus court : tout est caduc, courbe comprise, et la cause
/// est dite.
#[test]
#[covers("BUF.PASS.01")]
fn rewritten_file_voids_all() {
    let files = [
        ("h264_cpb_quarter", "f.ts"),
        ("es_h264", "f.h264"),
        ("mp4_h264_aac", "f.mp4"),
    ];
    for ((entry, name), shorter) in files.iter().flat_map(|f| [(*f, false), (*f, true)]) {
        let dir = tempfile::tempdir().unwrap();
        let bytes = std::fs::read(corpus_file(entry)).unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, &bytes).unwrap();
        let media = open_with(&path, Arc::new(FsResolver));
        let m = media.as_ref();
        let video = m.videos()[0].id;
        let done = analysed(m, video);
        std::thread::sleep(Duration::from_millis(20));
        let kept = if shorter {
            bytes.len() - bytes.len() / 50
        } else {
            bytes.len()
        };
        std::fs::write(&path, &bytes[..kept]).unwrap();
        let buffers = m.buffers_analysis().unwrap();
        let fine = buffers.fine(done.run, video, AxisTime(0), AxisTime(SECOND), &|| false);
        let said = match fine {
            Err(ma_core::AuReadError::Modified) => !shorter,
            Err(ma_core::AuReadError::Truncated { .. }) => shorter,
            _ => false,
        };
        assert!(said, "{name} {shorter} {fine:?}");
        let run = buffers
            .run(video, Families::default(), &|| false, &|_| {})
            .unwrap();
        assert_voided(m, video, run);
    }
}

/// L'analyse échoue parce que le fichier n'est plus celui de l'index, et n'a aucun résultat.
fn assert_voided(m: &dyn MediaFile, video: u32, run: RunId) {
    let buffers = m.buffers_analysis().unwrap();
    assert_eq!(status(m, video), RunStatus::Failed);
    let failure = buffers.failure(video);
    let modified = matches!(
        failure,
        Some(CheckError::Io(
            IoError::Modified | IoError::Truncated { .. }
        ))
    );
    assert!(modified, "{failure:?}");
    let s = results(m, video, run);
    assert_eq!((s.infos.len(), s.rules.len(), s.unjudged.len()), (0, 0, 0));
    assert_eq!(s.episodes.len(), 0);
    let store = m.store();
    for id in [CurveId::Eb, CurveId::Dpb, CPB, CurveId::CpbEstimated] {
        assert_eq!(store.curve_end(run, video, id).unwrap(), None, "{id:?}");
    }
    let point = store.curve_checkpoint(run, video, AxisTime(i64::MAX));
    assert!(point.unwrap().is_none());
    assert_eq!(messages(m).len(), 0);
}

/// Fichier qui a grandi depuis l'index : même issue, donc le même conseil, le rouvrir.
#[test]
#[covers("BUF.PASS.01")]
fn growing_file_says_reopen() {
    use std::io::Write as _;
    let dir = tempfile::tempdir().unwrap();
    let (bytes, _) = mux(plain(500, Some((25, 1)), at_25(0))).build();
    let path = dir.path().join("t.ts");
    std::fs::write(&path, &bytes).unwrap();
    let media = open_with(&path, Arc::new(FsResolver));
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    std::thread::sleep(Duration::from_millis(20));
    file.write_all(&bytes[..188 * 10]).unwrap();
    let buffers = media.buffers_analysis().unwrap();
    let run = buffers
        .run(VIDEO, Families::default(), &|| false, &|_| {})
        .unwrap();
    assert_voided(media.as_ref(), VIDEO, run);
}

/// Fichier coupé pendant la passe, courbe et points de reprise déjà envoyés : plus aucun résultat.
#[test]
#[covers("BUF.PASS.01")]
fn file_cut_during_the_pass_voids_all() {
    let dir = tempfile::tempdir().unwrap();
    let (bytes, _) = mux(plain(60_000, Some((25, 1)), at_25(0))).build();
    let path = dir.path().join("t.ts");
    std::fs::write(&path, &bytes).unwrap();
    let media = open_with(&path, Arc::new(FsResolver));
    let m = media.as_ref();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    let cut = Cell::new(false);
    let buffers = m.buffers_analysis().unwrap();
    let run = buffers
        .run(VIDEO, Families::default(), &|| false, &|part| {
            if part > 0.3 && !cut.replace(true) {
                let store = m.store();
                store.flush().unwrap();
                let run = store.current_track_run(RunKind::Buffers, VIDEO).unwrap();
                let sent = store.curve_end(run, VIDEO, CurveId::Eb).unwrap();
                assert!(sent.is_some());
                file.set_len(bytes.len() as u64 / 2).unwrap();
            }
        })
        .unwrap();
    assert!(cut.get());
    assert_voided(m, VIDEO, run);
}

/// Source qui, une fois `down`, ne se lit plus, puis ne se contrôle plus pour une autre cause.
#[derive(Debug)]
struct Failing {
    data: Vec<u8>,
    down: AtomicBool,
}

impl ReadAt for Failing {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        if self.down.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("lecture").into());
        }
        let from = usize::try_from(offset).unwrap().min(self.data.len());
        let n = buf.len().min(self.data.len() - from);
        buf[..n].copy_from_slice(&self.data[from..from + n]);
        Ok(n)
    }
}

impl SourceImpl for Failing {
    fn check_unchanged(&self) -> Result<(), IoError> {
        if self.down.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("contrôle").into());
        }
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Remote
    }
}

struct FailingAt(Arc<Failing>);

impl Resolver for FailingAt {
    fn open(&self, _: &Location) -> Result<Source, IoError> {
        Ok(Source::Http(Arc::clone(&self.0) as Arc<dyn SourceImpl>))
    }
}

/// Lecture puis contrôle final en échec : la première cause est la plus précise.
#[test]
#[covers("BUF.PASS.01")]
fn first_failure_is_the_one_said() {
    let (data, _) = mux(plain(60_000, Some((25, 1)), at_25(0))).build();
    let source = Arc::new(Failing {
        data,
        down: AtomicBool::new(false),
    });
    let media = open_with(Path::new("t.ts"), Arc::new(FailingAt(Arc::clone(&source))));
    let buffers = media.buffers_analysis().unwrap();
    buffers
        .run(VIDEO, Families::default(), &|| false, &|part| {
            source.down.store(part > 0.2, Ordering::SeqCst);
        })
        .unwrap();
    assert_eq!(status(media.as_ref(), VIDEO), RunStatus::Failed);
    let failure = format!("{:?}", buffers.failure(VIDEO).unwrap());
    assert!(failure.contains("lecture"), "{failure}");
}

/// Première variante du manifeste `at`, indexée.
fn open_hls(at: &Location, resolver: Arc<dyn Resolver>, ws: &Arc<Workspace>) -> Box<dyn MediaFile> {
    let manifest = open_manifest(at, &resolver, &AtomicBool::new(false)).unwrap();
    let input = VariantInput {
        resolver,
        cache: ws.create_seg_cache().unwrap(),
        cancel: Arc::new(AtomicBool::new(false)),
        workspace: Arc::clone(ws),
        reconstructed: None,
        dash_indexes: None,
    };
    let media = Registry::mvp_opts(OpenOptions {
        syntax: Launch::OnDemand,
        ..OpenOptions::default()
    })
    .open_variant(
        &manifest,
        VariantRef::Variant(0),
        input,
        ws.create_store(StoreOptions::default()).unwrap(),
    )
    .unwrap();
    wait_indexed(media.as_ref());
    media
}

/// Deux codages indépendants, coupés dans de plus longs et joints par `EXT-X-DISCONTINUITY`. L'attente initiale
/// du second dépasse ce que laisse la fin du premier : chacun est conforme, la jonction n'accuse personne.
#[test]
#[covers("HRD.CPB.01")]
fn a_declared_junction_restarts_the_cpb() {
    // Fin d'un codage, puis début de l'autre : le premier retrait du second dit 50, le dernier du premier 48.
    let part = |n: i64, initial| {
        let stream = HrdStream {
            pairs: false,
            bytes: 8_000,
            initial,
            ..PAIRS
        };
        stream.aus((25, 75), 90_000 + 180_000 * n)
    };
    let parts = [part(0, 9_000), part(1, 40_500)];
    let muxed = |aus| {
        let mux = TstdMux::constant(4_600_000).video(Codec::H264, aus);
        mux.build().0
    };
    let cpb = |s: &Seen| -> Vec<String> {
        let of = s.faults().into_iter().filter(|r| r.starts_with("buf-cpb"));
        of.map(str::to_owned).collect()
    };
    let dir = tempfile::tempdir().unwrap();
    let mut list = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n".to_owned();
    for (n, aus) in parts.iter().enumerate() {
        std::fs::write(dir.path().join(format!("{n}.ts")), muxed(aus.clone())).unwrap();
        list += ["", "#EXT-X-DISCONTINUITY\n"][n];
        writeln!(list, "#EXTINF:2.0,\n{n}.ts").unwrap();
    }
    list += "#EXT-X-ENDLIST\n";
    let path = dir.path().join("index.m3u8");
    std::fs::write(&path, list).unwrap();
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = open_hls(&Location::File(path), Arc::new(FsResolver), &ws);
    let s = analysed(media.as_ref(), media.videos()[0].id);
    assert_eq!(cpb(&s), [""; 0], "{:#?}", s.episodes);
    let rule = "buf-cpb-initial-delay";
    assert_eq!(s.verdict(rule), Verdict::Green, "{:?}", s.unjudged);
    // Dans un seul TS, rien ne sépare les deux : la faute est réelle.
    let one = open("t.ts", &muxed(parts.concat()));
    let s = analysed(one.media.as_ref(), VIDEO);
    assert!(cpb(&s).iter().any(|r| r == rule), "{:#?}", s.episodes);
}

/// Segment injoignable pendant la passe : le reste est suivi, la vraie cause est dite, et rien n'est
/// reproché aux images voisines.
#[test]
#[covers("BUF.PASS.01")]
fn lost_segments_named() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 4));
    let server = TestServer::start(fx.dir().to_path_buf());
    let cancel = Arc::new(AtomicBool::new(false));
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        client,
        Arc::clone(&cancel),
        Arc::new(FsResolver),
    ));
    let ws = Arc::new(Workspace::temporary().unwrap());
    let master = Location::Url(server.url(fx.master()));
    let media = open_hls(&master, resolver, &ws);
    let m = media.as_ref();
    let video = m.videos()[0].id;
    let whole = analysed(m, video);
    assert_eq!(whole.faults(), [""; 0]);

    // Le cache vidé, sauf le dernier segment lu, gardé en mémoire.
    clear_cache(&ws);
    let au = m.source(video).unwrap();
    au.read_au(au.len() - 1, &mut Vec::new()).unwrap();
    clear_cache(&ws);
    let path = fx.segment(0, 1);
    server.fault(&path, Fault::NotFound);
    let s = analysed(m, video);
    assert_eq!(s.faults(), [""; 0], "{:?}", s.episodes);
    let said = messages(m);
    let lost: Vec<_> = said
        .iter()
        .filter(|x| x.id == "vid-pass-segments-unreachable")
        .collect();
    assert_eq!(lost.len(), 1, "{said:#?}");
    assert_eq!(param(lost[0], "segments"), &Param::UInt(1));
    assert_eq!(param(lost[0], "status"), &Param::UInt(404));
    assert_eq!(s.verdict("buf-dpb-overflow"), Verdict::Partial);
    assert!(
        s.whys("buf-dpb-overflow").contains(&"loss"),
        "{:?}",
        s.unjudged
    );

    server.clear_faults(&path);
    let again = analysed(m, video);
    assert_eq!(again.unjudged, whole.unjudged);
    assert!(
        messages(m)
            .iter()
            .all(|x| x.id != "vid-pass-segments-unreachable")
    );
}

fn clear_cache(ws: &Workspace) {
    let dirs = std::fs::read_dir(ws.dir())
        .unwrap()
        .map(|e| e.unwrap().path());
    for p in dirs.filter(|p| p.extension().is_some_and(|x| x == "segs")) {
        for f in std::fs::read_dir(&p).unwrap() {
            std::fs::remove_file(f.unwrap().path()).unwrap();
        }
    }
}

/// Une panique finit en échec, dit ; l'analyse suivante repart de rien.
#[test]
#[covers("BUF.PASS.01")]
fn panic_ends_as_failed() {
    let media = ts(mux(plain(100, Some((25, 1)), at_25(0))));
    let m = media.media.as_ref();
    let buffers = m.buffers_analysis().unwrap();
    let asked = Cell::new(0);
    // Avant le travail, puis pendant.
    for last in [0, 2] {
        asked.set(0);
        let cancel = || {
            asked.set(asked.get() + 1);
            assert!(asked.get() <= last, "essai");
            false
        };
        buffers
            .run(VIDEO, Families::default(), &cancel, &|_| {})
            .unwrap();
        assert_eq!(status(m, VIDEO), RunStatus::Failed);
        let failure = buffers.failure(VIDEO);
        assert!(matches!(failure, Some(CheckError::Panicked)), "{failure:?}");
    }
    assert_eq!(analysed(m, VIDEO).faults(), [""; 0]);
    assert!(buffers.failure(VIDEO).is_none());
    // Vidéo inconnue : un échec dit, pas une analyse vide.
    buffers
        .run(0x1ABC, Families::default(), &|| false, &|_| {})
        .unwrap();
    assert_eq!(status(m, 0x1ABC), RunStatus::Failed);
}

// ------------------------------------------------------------------ corpus

/// Détail exact d'une seconde loin dans un flux au-dessus du débit de son niveau : MB y grossit sans fin, et la fenêtre
/// repart quand même d'un point de reprise proche (`--release`).
#[test]
#[ignore = "mesure"]
fn fine_window_far_into_an_overflow() {
    let Some(path) = corpus_file_if_present("ts_cbr25_loop") else {
        println!("ts_cbr25_loop : absent");
        return;
    };
    let media = open_with(&path, Arc::new(FsResolver));
    let video = media.videos()[0].id;
    let buffers = media.buffers_analysis().unwrap();
    let t = Instant::now();
    let s = analysed(media.as_ref(), video);
    println!("passe : {:?}", t.elapsed());
    for at in [20, 80, 120, 200] {
        let from = AxisTime(at * SECOND);
        let point = media.store().curve_checkpoint(s.run, video, from).unwrap();
        let point = point.expect("point de reprise");
        let t = Instant::now();
        let to = AxisTime(from.0 + SECOND);
        let fine = buffers.fine(s.run, video, from, to, &|| false).unwrap();
        let took = t.elapsed();
        println!(
            "{at} s : {took:?}, reprise à {} s, {} octets",
            point.t.0 / SECOND,
            point.state.len()
        );
        assert!(fine.pictures.len() >= 25, "{at}");
        assert!(from.0 - point.t.0 < 45 * SECOND, "{at} : {}", point.t.0);
    }
}
