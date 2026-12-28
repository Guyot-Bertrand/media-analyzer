//! Analyse des buffers (M8f) : TS, MP4 et ES ouverts par le registre, courbes et règles relues en base.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_core::{AxisTime, Codec, Param, Severity};
use ma_io::IoError;
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{NetResolver, VariantRef, open_manifest};
use ma_open::{
    CheckError, FsResolver, Launch, Location, MediaFile, OpenOptions, Registry, Resolver,
    VariantInput,
};
use ma_store::{
    CurveId, CurveInfoRow, CurveStats, EpisodeRow, MessageFilter, PageFrom, ReadLane,
    RuleResultRow, RuleUnjudgedRow, RunId, RunKind, RunStatus, StoreOptions, StoredMessage,
    Workspace,
};
use ma_testkit::bmff::{Layout, Mp4Spec, SampleEntrySpec, TrackSpec, build, es_samples};
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::{Fault, TestServer};
use ma_testkit::tstd_mux::{PMT_PID, TstdMux, VIDEO_PID};
use ma_testkit::{all, corpus_file, corpus_file_if_present};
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

    /// Une ligne : règles vertes, et pour les autres ce qui manque.
    fn summary(&self) -> String {
        let mut whys: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for u in &self.unjudged {
            let edge = if u.edge { "~" } else { "" };
            let key = format!("{edge}{} ×{}", u.why, u.count);
            whys.entry(key).or_default().push(&u.rule);
        }
        let green: Vec<_> = self.rules.iter().map(|r| &*r.rule).collect();
        let green: Vec<_> = green
            .into_iter()
            .filter(|r| self.verdict(r) == Verdict::Green)
            .collect();
        format!("verts {green:?} ; non jugés {whys:?}")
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
    let run = buffers.run(video, &|| false, &|_| {}).unwrap();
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
            let media = open("t.ts", &bytes[from * 188..last * 188]);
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
}

// ------------------------------------------------------------------ entrées hostiles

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
            let run = buffers.run(v.id, &|| false, &|_| {}).unwrap();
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
        .run(VIDEO, &|| half.get(), &|part| {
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
            buffers.run(VIDEO, &cancel, &|_| {}).unwrap();
            let took = asked.get().unwrap().elapsed();
            assert_eq!(status(m, VIDEO), RunStatus::Cancelled, "{wait}");
            assert!(took < Duration::from_millis(500), "{wait} : {took:?}");
        }
        // Une fenêtre fine s'arrête de même.
        let t0 = Instant::now();
        let run = buffers.run(VIDEO, &|| true, &|_| {}).unwrap();
        let fine = buffers.fine(run, VIDEO, AxisTime(0), AxisTime(SECOND), &|| {
            t0.elapsed() > Duration::from_millis(5)
        });
        assert!(t0.elapsed() < Duration::from_millis(500), "{fine:?}");
    }
}

/// Même contenu réécrit après l'index : tout est caduc, courbe comprise, et la cause est dite.
#[test]
#[covers("BUF.PASS.01")]
fn rewritten_file_voids_all() {
    for (entry, name) in [
        ("h264_cpb_quarter", "f.ts"),
        ("es_h264", "f.h264"),
        ("mp4_h264_aac", "f.mp4"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let bytes = std::fs::read(corpus_file(entry)).unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, &bytes).unwrap();
        let media = open_with(&path, Arc::new(FsResolver));
        let m = media.as_ref();
        let video = m.videos()[0].id;
        let done = analysed(m, video);
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&path, &bytes).unwrap();
        let buffers = m.buffers_analysis().unwrap();
        let fine = buffers.fine(done.run, video, AxisTime(0), AxisTime(SECOND), &|| false);
        assert!(
            matches!(fine, Err(ma_core::AuReadError::Modified)),
            "{fine:?}"
        );
        assert_voided(m, video);
    }
}

/// L'analyse échoue parce que le fichier n'est plus celui de l'index, et n'a aucun résultat.
fn assert_voided(m: &dyn MediaFile, video: u32) {
    let buffers = m.buffers_analysis().unwrap();
    let run = buffers.run(video, &|| false, &|_| {}).unwrap();
    assert_eq!(status(m, video), RunStatus::Failed);
    let failure = buffers.failure(video);
    let modified = matches!(failure, Some(CheckError::Io(IoError::Modified)));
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
    assert_voided(media.as_ref(), VIDEO);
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
    let manifest = open_manifest(&master, &resolver, &AtomicBool::new(false)).unwrap();
    let input = VariantInput {
        resolver,
        cache: ws.create_seg_cache().unwrap(),
        cancel,
        workspace: Arc::clone(&ws),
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
    let m = media.as_ref();
    wait_indexed(m);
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
        buffers.run(VIDEO, &cancel, &|_| {}).unwrap();
        assert_eq!(status(m, VIDEO), RunStatus::Failed);
        let failure = buffers.failure(VIDEO);
        assert!(matches!(failure, Some(CheckError::Panicked)), "{failure:?}");
    }
    assert_eq!(analysed(m, VIDEO).faults(), [""; 0]);
    assert!(buffers.failure(VIDEO).is_none());
    // Vidéo inconnue : un échec dit, pas une analyse vide.
    buffers.run(0x1ABC, &|| false, &|_| {}).unwrap();
    assert_eq!(status(m, 0x1ABC), RunStatus::Failed);
}

// ------------------------------------------------------------------ corpus

/// Fautes d'un fichier sain, et ce qui n'y est pas jugé.
fn accused(name: &str, path: &Path) -> Vec<String> {
    let media = open_with(path, Arc::new(FsResolver));
    let mut wrong = Vec::new();
    for v in media.videos() {
        let t = Instant::now();
        let s = analysed(media.as_ref(), v.id);
        let took = t.elapsed();
        println!(
            "{name} {} {:?} {took:?}\n    {}",
            v.id,
            v.codec,
            s.summary()
        );
        for i in &s.infos {
            println!("    {:?} {:?}", i.curve, i.stats);
        }
        for e in s.episodes.iter().filter(|e| e.rule != "buf-unjudged") {
            let line = format!(
                "{name} {} : {} image {} pire {} ×{} à {} ms",
                v.id,
                e.rule,
                e.first_idx,
                e.worst,
                e.count,
                e.start.0 / 27_000
            );
            let known = proven(name, &e.rule);
            println!("  {} {line}", if known { "prouvé" } else { "!!" });
            if !known {
                wrong.push(line);
            }
        }
    }
    media.close();
    wrong
}

/// Défauts de buffers prouvés de fichiers sains pour le reste : chaque valeur est retrouvée par une simulation
/// naïve, écrite à part. Ils viennent de `FFmpeg`, qui multiplexe sans suivre le T-STD.
const PROVEN: [(&[&str], &[&str]); 5] = [
    // Jusqu'à 15,2 Mb/s entre deux PCR ; TB d'un niveau 4 se vide à 14,52 Mb/s.
    (
        &["hevc_720p_open_gop", "hevc_720p_open_gop_from_cra"],
        &["buf-tb-overflow"],
    ),
    // 541 et 525 Ko reçus avant leur DTS, pour 239 Ko de TB, MB et EB.
    (
        &["mpeg2_576i_closed", "mpeg2_576i_open"],
        &["buf-mb-overflow", "buf-mb-not-empty"],
    ),
    // FFmpeg ajoute à chaque image un délimiteur de 6 octets que x264 n'a pas compté dans son HRD :
    // 4,4 périodes de 90 kHz de plus par GOP.
    (&["ts_cbr25", "ts_cbr25_loop"], &["buf-cpb-initial-delay"]),
    // 24,5 Mb/s au niveau 3.2, dont MB se vide à 24 Mb/s : il se remplit, en 13 s.
    (&["ts_cbr25_loop"], &["buf-mb-overflow", "buf-eb-underflow"]),
    // Niveau 1.2, profil High : TB se vide à 0,69 Mb/s et MB à 0,46 Mb/s, et les images partent d'un bloc au
    // débit du multiplex.
    (&["mpts_long"], &["buf-tb-overflow", "buf-mb-overflow"]),
];

fn proven(name: &str, rule: &str) -> bool {
    let of = |(names, rules): &(&[&str], &[&str])| names.contains(&name) && rules.contains(&rule);
    PROVEN.iter().any(of)
}

/// Aucun flux sain du corpus n'est accusé, sauf d'un défaut prouvé ; dit ce qui n'y est pas jugé, et pourquoi. `cargo nextest run -p
/// ma-open --test buffers --run-ignored only --no-capture`.
#[test]
#[ignore = "mesure"]
fn clean_corpus_is_not_accused() {
    let (mut wrong, mut count) = (Vec::new(), 0);
    for e in all().iter().filter(|e| e.clean && !e.big) {
        let kind = Path::new(&e.file).extension().and_then(|x| x.to_str());
        if !matches!(
            kind,
            Some("ts" | "m2ts" | "mp4" | "mov" | "h264" | "hevc" | "m2v")
        ) {
            continue;
        }
        wrong.extend(accused(&e.name, &corpus_file(&e.name)));
        count += 1;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(count >= 20, "{count}");
}

/// De même des gros fichiers, avec la durée de chaque analyse (`--release`).
#[test]
#[ignore = "mesure"]
fn big_clean_files_are_not_accused() {
    let mut wrong = Vec::new();
    // Un seul fichier à la fois : son nom dans `MA_ONLY`.
    let only = std::env::var("MA_ONLY").ok();
    let wanted = |name: &str| only.as_deref().is_none_or(|o| o == name);
    for e in all().iter().filter(|e| e.clean && e.big && wanted(&e.name)) {
        match corpus_file_if_present(&e.name) {
            Some(path) => wrong.extend(accused(&e.name, &path)),
            None => println!("{} : absent", e.name),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
