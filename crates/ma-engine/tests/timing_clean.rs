//! Absence de faux positifs du timing et des buffers (M8f) : les deux analyses entières, comme l'application les
//! lance, sur tout ce que le corpus tient pour sain ; et chaque règle du catalogue, levée pour de vrai.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_buffer::{Buf, Cpb, CpbParams, HrdAu, HrdTest, Sink};
use ma_core::facts::HrdRate;
use ma_core::{
    BufferingPeriod, Codec, EpisodeRule, InitialDelay, Rational, Severity, StampFlags, UnjudgedWhy,
};
use ma_open::ott::{open_dash_manifest, open_manifest};
use ma_open::{
    Families, FsResolver, Launch, Location, MediaFile, OpenOptions, Registry, Resolver,
    TimingOptions, VariantInput, VariantRef,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, Workspace};
use ma_testkit::tstd_mux::{PCR_PID, PMT_PID, TestAu, TstdMux, VIDEO_PID};
use ma_testkit::{
    CorpusEntry, all, corpus_file, corpus_file_if_present, public_file, public_streams,
};
use ma_trace::covers;

#[path = "../../ma-open/tests/common/made.rs"]
mod made;
use made::{OWN, RATE, at_25, open, open_with, plain, wait_indexed};

/// Première image, pire valeur et nombre d'épisodes d'une règle.
type Sum = (u32, i64, usize);

/// Ce que les deux analyses disent d'un fichier.
#[derive(Debug, Default)]
struct Raised {
    /// Épisodes, par vidéo et par règle ; sans ce qui n'est pas jugé.
    faults: BTreeMap<(u32, String), Sum>,
    /// Messages, tels que le rapport les montre.
    messages: BTreeMap<String, Severity>,
    /// Règles jugées sur chaque vidéo, par chaque analyse, sans l'estimation, qui ne juge rien.
    judged: BTreeMap<(u32, &'static str), BTreeSet<String>>,
}

impl Raised {
    fn ids(&self) -> BTreeSet<&str> {
        self.messages.keys().map(String::as_str).collect()
    }
}

/// Timing, au seuil par défaut, puis buffers, sur chaque vidéo.
fn raised(media: &dyn MediaFile) -> Raised {
    let mut out = Raised::default();
    let store = media.store();
    for v in media.videos() {
        let options = TimingOptions {
            threshold_ms: 40,
            families: Families::default(),
        };
        let timing = media.timing_analysis().expect("timing");
        let first = timing.run(v.id, None, options, &|| false).expect("timing");
        assert!(timing.failure(v.id).is_none(), "{:?}", timing.failure(v.id));
        let buffers = media.buffers_analysis().expect("buffers");
        let second = buffers
            .run(v.id, Families::default(), &|| false, &|_| {})
            .expect("buffers");
        let failure = buffers.failure(v.id);
        assert!(failure.is_none(), "{failure:?}");
        let start = timing.picture_times(v.id, 0, &|| false).expect("index");
        let stamped = start.is_some_and(|t| t.pts.is_some() || t.dts.is_some());
        for (run, pass) in [(first, "timing"), (second, "buffers")] {
            // Un flux élémentaire n'a aucun horodatage : rien à juger dans son timing.
            let raw = pass == "timing" && !stamped;
            let mut judged = BTreeSet::new();
            let (rules, _) = store.rule_results(run, v.id).expect("règles");
            let rules = rules.into_iter().filter(|r| r.judged);
            judged.extend(
                rules
                    .map(|r| r.rule)
                    .filter(|r| *r != "buf-estimated-underflow"),
            );
            if !raw {
                out.judged.insert((v.id, pass), judged);
            }
            for e in store.episodes(run, v.id).expect("épisodes") {
                if e.rule == "buf-unjudged" {
                    continue;
                }
                let of = out.faults.entry((v.id, e.rule));
                let sum = of.or_insert((e.first_idx, 0, 0));
                *sum = (sum.0.min(e.first_idx), sum.1.max(e.worst.abs()), sum.2 + 1);
            }
        }
    }
    store.flush().expect("base");
    let all = MessageFilter::default();
    let rows = store.messages(&all, PageFrom::Start, 100_000);
    let rows = rows.expect("messages").into_iter();
    let ours = |id: &str| id.starts_with("tim-") || id.starts_with("buf-");
    out.messages = rows
        .filter(|m| ours(&m.id))
        .map(|m| (m.id, m.severity))
        .collect();
    media.close();
    out
}

fn file(path: &Path) -> Raised {
    raised(open_with(path, Arc::new(FsResolver)).as_ref())
}

/// Première variante du manifeste local `path`.
fn variant(path: &Path) -> Raised {
    let ws = Arc::new(Workspace::temporary().expect("espace"));
    let cancel = Arc::new(AtomicBool::new(false));
    let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
    let at = Location::File(path.to_path_buf());
    let dash = path.extension().is_some_and(|e| e == "mpd");
    let open = if dash {
        open_dash_manifest
    } else {
        open_manifest
    };
    let manifest = open(&at, &resolver, &cancel).expect("manifeste");
    let input = VariantInput {
        resolver,
        cache: ws.create_seg_cache().expect("cache"),
        cancel,
        workspace: Arc::clone(&ws),
        reconstructed: None,
        dash_indexes: dash.then(Arc::default),
    };
    let store = ws.create_store(StoreOptions::default()).expect("base");
    let media = Registry::mvp_opts(OpenOptions {
        syntax: Launch::OnDemand,
        ..OpenOptions::default()
    })
    .open_variant(&manifest, VariantRef::Variant(0), input, store)
    .unwrap_or_else(|e| panic!("{} : {e}", path.display()));
    wait_indexed(media.as_ref());
    raised(media.as_ref())
}

// ------------------------------------------------------------------ rien sur ce qui est sain

/// Fichier, vidéo, règle.
type Proven = (&'static str, u32, &'static str, Sum);

/// Défauts vrais de fichiers sains pour le reste (`timing_except` du manifeste) : une simulation
/// naïve, écrite à part, accuse les mêmes fichiers, à 1,5 % près (origine de l'écart non cherchée) ; elle ne couvre pas
/// `buf-mb-not-empty` (`docs/24-mesures-m8f.md`). Avec leur vidéo, leur première
/// image, leur pire valeur et leur nombre d'épisodes : une faute de plus, ou qui empire, se voit. Ils viennent de
/// `FFmpeg`, qui multiplexe sans suivre le T-STD, et de la mise en boucle.
const PROVEN: [Proven; 24] = [
    // Jusqu'à 15,2 Mb/s entre deux PCR ; TB d'un niveau 4 se vide à 14,52 Mb/s.
    ("hevc_720p_open_gop", 256, "buf-tb-overflow", (99, 1659, 1)),
    (
        "hevc_720p_open_gop_from_cra",
        256,
        "buf-tb-overflow",
        (50, 1659, 1),
    ),
    // 541 et 525 Ko reçus avant leur DTS, pour 239 Ko de TB, MB et EB.
    (
        "mpeg2_576i_closed",
        256,
        "buf-mb-not-empty",
        (33, 125_323_621, 1),
    ),
    ("mpeg2_576i_closed", 256, "buf-mb-overflow", (8, 312_058, 1)),
    (
        "mpeg2_576i_open",
        256,
        "buf-mb-not-empty",
        (32, 125_567_716, 1),
    ),
    ("mpeg2_576i_open", 256, "buf-mb-overflow", (8, 295_985, 1)),
    // FFmpeg ajoute à chaque image un délimiteur de 6 octets que x264 n'a pas compté dans son HRD :
    // 4,4 périodes de 90 kHz de plus par GOP. Relu en boucle, 24,5 Mb/s au niveau 3.2, dont MB se vide à
    // 24 Mb/s : il se remplit, en 13 s. Sa pire valeur est celle du plafond de la simulation (65 536 morceaux), qui
    // repart alors de zéro ; le vrai flux déborde plus encore.
    ("ts_cbr25_loop", 256, "buf-cpb-initial-delay", (25, 39, 23)),
    (
        "ts_cbr25_loop",
        256,
        "buf-eb-underflow",
        (500, 88_295_778, 2),
    ),
    (
        "ts_cbr25_loop",
        256,
        "buf-mb-overflow",
        (343, 12_044_829, 2),
    ),
    // Deux images de même PTS à chaque raccord de la boucle.
    (
        "ts_cbr25_loop",
        256,
        "tim-cadence-step",
        (250, 1_080_000, 22),
    ),
    ("mp4_long", 1, "tim-cadence-step", (250, 1_080_000, 22)),
    ("ts_cbr25", 256, "buf-cpb-initial-delay", (25, 39, 1)),
    // Niveau 1.2, profil High : TB se vide à 0,69 Mb/s et MB à 0,46 Mb/s, et les images partent d'un bloc au
    // débit du multiplex.
    ("mpts_long", 256, "buf-mb-overflow", (76, 1967, 1000)),
    ("mpts_long", 256, "buf-tb-overflow", (0, 4202, 1)),
    ("mpts_long", 259, "buf-mb-overflow", (76, 1967, 1000)),
    ("mpts_long", 259, "buf-tb-overflow", (0, 4172, 1)),
    ("mpts_long", 262, "buf-mb-overflow", (76, 1967, 980)),
    ("mpts_long", 262, "buf-tb-overflow", (0, 4136, 1)),
    ("mpts_long", 265, "buf-mb-overflow", (76, 1967, 893)),
    ("mpts_long", 265, "buf-tb-overflow", (0, 4091, 1)),
    ("mpts_long", 268, "buf-mb-overflow", (76, 1967, 869)),
    ("mpts_long", 268, "buf-tb-overflow", (0, 4032, 1)),
    ("mpts_long", 271, "buf-mb-overflow", (76, 1967, 813)),
    ("mpts_long", 271, "buf-tb-overflow", (0, 3955, 1)),
];

/// Le seul flux de conformité de l'UIT-T en défaut. Ses `buffering_period` des images 32 et 64 répètent 45 000, le délai
/// de la première ; C-19 (H.265) n'y admet que 33 875 et 32 065, au débit constant de 599 040 bit/s qu'il déclare. Calculé
/// aussi à la main, d'après la taille de ses images.
const ITU: [Proven; 1] = [(
    "HRD_A_Fujitsu_3",
    0,
    "buf-cpb-initial-delay",
    (32, 12_935, 2),
)];

/// Ce que `found` a de plus, ou de moins, que les défauts prouvés de `name`.
fn check(name: &str, found: &Raised) {
    let known = PROVEN.iter().chain(&ITU).filter(|p| p.0 == name);
    let known: BTreeMap<_, _> = known.map(|p| ((p.1, p.2.to_owned()), p.3)).collect();
    assert_eq!(found.faults, known, "{name}");
    // « Aucun constat » ne vaut que si quelque chose a été jugé.
    assert!(!found.judged.is_empty(), "{name} : aucune vidéo");
    // Chaque analyse pour elle-même : les règles de l'une ne disent rien de l'autre.
    for ((video, pass), rules) in &found.judged {
        assert!(
            !rules.is_empty(),
            "{name} {video}, {pass} : rien n'est jugé"
        );
    }
    let rules: BTreeSet<_> = known.keys().map(|k| k.1.as_str()).collect();
    for (id, severity) in &found.messages {
        let info = *severity == Severity::Info;
        assert!(info || rules.contains(id.as_str()), "{name} : {id}");
    }
}

#[covers("BUF.CLEAN.01")]
#[test]
#[should_panic(expected = "rien n'est jugé")]
fn a_file_whose_buffers_nothing_judges_is_not_clean() {
    let timing = BTreeSet::from(["tim-dts-not-increasing".to_owned()]);
    let silent = Raised {
        judged: BTreeMap::from([((1, "timing"), timing), ((1, "buffers"), BTreeSet::new())]),
        ..Raised::default()
    };
    check("muet", &silent);
}

/// Le manifeste et la table disent les mêmes règles.
#[covers("BUF.CLEAN.01")]
#[test]
fn proven_defects_are_the_ones_of_the_manifest() {
    let of = |e: &CorpusEntry| (e.name.clone(), e.timing_except.iter().cloned().collect());
    let entries = all().iter().filter(|e| !e.timing_except.is_empty());
    let manifest: BTreeMap<String, BTreeSet<String>> = entries.map(of).collect();
    let mut table: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, _, rule, _) in PROVEN {
        let of = table.entry(name.to_owned()).or_default();
        of.insert(rule.to_owned());
    }
    assert_eq!(manifest, table);
}

/// Aucun constat sur ce que le corpus tient pour sain, information comprise, hors des défauts prouvés. Un test par
/// groupe, pour qu'ils aillent ensemble.
mod clean_corpus_no_timing_error_or_warning {
    use super::*;

    const GROUPS: usize = 4;

    fn group(n: usize) {
        let small = all().iter().filter(|e| e.clean && !e.big);
        let mut seen = 0;
        for e in small.skip(n).step_by(GROUPS) {
            check(&e.name, &file(&corpus_file(&e.name)));
            seen += 1;
        }
        assert!(seen >= 15, "{seen}");
    }

    macro_rules! groups {
        ($($name:ident: $n:expr),*) => {$(
            #[covers("BUF.CLEAN.01")]
            #[test]
            fn $name() {
                group($n);
            }
        )*};
    }
    groups!(one: 0, two: 1, three: 2, four: 3);

    /// Dossiers HLS et DASH sains : `clean` ne parle que des fichiers seuls.
    #[covers("BUF.CLEAN.01")]
    #[test]
    fn manifests() {
        for name in [
            "hls_ts_ref",
            "hls_ts_window",
            "hls_cmaf",
            "dash_template_number",
            "dash_template_time",
            "dash_timeline_number",
            "dash_single_file",
            "dash_list",
            "dash_events",
            "dash_ts",
            "dash_multiperiod",
            "dash_dynamic",
        ] {
            check(name, &variant(&corpus_file(name)));
        }
    }

    /// Un gros fichier. Absent, l'essai échoue : rien n'aurait été contrôlé.
    fn big(name: &str) {
        let of = all().iter().find(|e| e.name == name).expect(name);
        assert!(of.clean && of.big, "{name}");
        let path = corpus_file_if_present(name);
        let path = path.unwrap_or_else(|| {
            panic!("{name} absent : non contrôlé (cargo xtask corpus gen --big)")
        });
        check(name, &file(&path));
    }

    const BIG: [&str; 4] = ["uhd_big", "mpts_long", "ts_cbr25_loop", "mp4_long"];

    macro_rules! big {
        ($($name:ident: $n:expr),*) => {$(
            #[covers("BUF.CLEAN.01")]
            #[test]
            fn $name() {
                big(BIG[$n]);
            }
        )*};
    }
    big!(big_uhd: 0, big_programs: 1, big_loop: 2, big_mp4: 3);

    #[test]
    fn every_big_file_has_its_test() {
        let there = all().iter().filter(|e| e.clean && e.big);
        let there: BTreeSet<_> = there.map(|e| e.name.as_str()).collect();
        assert_eq!(there, BIG.into_iter().collect());
    }

    /// Flux de conformité de l'UIT-T : leur DPB et leur HRD tiennent.
    #[covers("BUF.CLEAN.01")]
    #[test]
    fn itu_streams() {
        for codec in [Codec::H264, Codec::Hevc] {
            for s in public_streams(codec) {
                check(&s.name, &file(&public_file(&s.name)));
            }
        }
    }
}

// ------------------------------------------------------------------ chaque règle, levée

/// Règles d'un flux de `aus`, à `rate`, dont la PMT porte `descriptors` pour la vidéo.
fn stream(rate: u64, codec: Codec, aus: Vec<TestAu>, descriptors: &[u8]) -> Raised {
    use ma_ts::testutil::{pmt, psi_packets};
    let (mut bytes, _) = TstdMux::constant(rate).video(codec, aus).build();
    if !descriptors.is_empty() {
        let kind = match codec {
            Codec::H264 => 0x1B,
            Codec::Hevc => 0x24,
            Codec::Mpeg2 => 0x02,
        };
        let table = pmt(1, 0, PCR_PID, &[], &[(kind, VIDEO_PID, descriptors)]);
        for p in bytes.as_chunks_mut::<188>().0 {
            if u16::from_be_bytes([p[1], p[2]]) & 0x1FFF == PMT_PID {
                *p = psi_packets(PMT_PID, &table, p[3] & 15)[0];
            }
        }
    }
    raised(open("t.ts", &bytes).media.as_ref())
}

/// Images d'un TS du corpus, avec leurs horodatages.
fn pictures(name: &str) -> Vec<TestAu> {
    let media = open_with(&corpus_file(name), Arc::new(FsResolver));
    let video = media.videos()[0].id;
    let source = media.source(video).expect("vidéo");
    let timing = media.timing_analysis().expect("timing");
    let one = |i| {
        let mut bytes = Vec::new();
        source.read_au(i, &mut bytes).expect("image");
        let t = timing.picture_times(video, i, &|| false).expect("index");
        let t = t.expect("image");
        let pts = t.pts.expect("PTS") / 300;
        let dts = t.dts.map(|d| d / 300).filter(|d| *d != pts);
        TestAu {
            bytes,
            pts,
            dts,
            stamps: if dts.is_some() { both() } else { OWN },
        }
    };
    (0..source.len()).map(one).collect()
}

fn both() -> StampFlags {
    OWN.with(StampFlags::DTS)
}

/// NAL H.264 de bourrage de `n` octets.
fn filler(n: usize) -> Vec<u8> {
    let mut nal = vec![0, 0, 0, 1, 0x0C];
    nal.resize(n - 1, 0xFF);
    nal.push(0x80);
    nal
}

/// H.264 sans ses SEI : code de début suivi d'un NAL de type 6, jusqu'au code suivant.
fn without_sei(au: &[u8]) -> Vec<u8> {
    let start = |i: &usize| au[*i..].starts_with(&[0, 0, 1]);
    let mut starts: Vec<_> = (0..au.len()).filter(start).collect();
    starts.push(au.len());
    let mut out = Vec::new();
    for w in starts.windows(2) {
        if au[w[0] + 3] & 0x1F != 6 {
            out.extend_from_slice(&au[w[0]..w[1]]);
        }
    }
    out
}

/// Multiplie le `vbv_delay` d'une image MPEG-2.
fn longer_delay(au: &mut [u8], by: u32) {
    let code = au.windows(4).position(|w| w == [0, 0, 1, 0]);
    // `temporal_reference` (10 bits), `picture_coding_type` (3), `vbv_delay` (16).
    let at = code.expect("image") + 5;
    let word = u32::from_be_bytes([au[at], au[at + 1], au[at + 2], 0]);
    let delay = ((word >> 11 & 0xFFFF) * by).min(0xFFFE);
    let new = word & !(0xFFFF << 11) | delay << 11;
    au[at..at + 3].copy_from_slice(&new.to_be_bytes()[..3]);
}

/// Flux fabriqués, et les règles que chacun doit lever.
fn made_faults() -> Vec<(Raised, &'static [&'static str])> {
    let mut stamps = plain(200, Some((25, 1)), at_25(0));
    let dts = |aus: &mut [TestAu], i: usize, dts| {
        (aus[i].dts, aus[i].stamps) = (Some(dts), both());
    };
    let of = |aus: &[TestAu], i: usize| aus[i].pts;
    let (late, same, back) = (of(&stamps, 50) + 900, of(&stamps, 80), of(&stamps, 109));
    dts(&mut stamps, 50, late);
    dts(&mut stamps, 80, same);
    dts(&mut stamps, 110, back);
    stamps[140].stamps = StampFlags::OWN_PES;
    stamps[0].stamps = StampFlags::OWN_PES;
    stamps[160].stamps = StampFlags::OWN_PES.with(StampFlags::FORBIDDEN);

    // Niveau 1 : une image de 30 Ko, plus grosse que MB et EB, reçue en 120 ms.
    let mut small = plain(200, Some((25, 1)), at_25(0));
    for au in &mut small {
        let sps = au.bytes.windows(4).position(|w| w == [0x67, 0x4D, 0, 40]);
        if let Some(at) = sps {
            au.bytes[at + 3] = 10;
        }
    }
    small[60].bytes.extend(filler(30_000));

    // Reçues 11 s avant leur décodage.
    let early = plain(100, Some((25, 1)), |i| 90 * 12_000 + i * 3_600);
    let places = made::plan(&early, |i| 27_000 * (1_000 + i * 40));
    let early = made::ts(made::mux(early).place(places));

    let mut hrd = pictures("h264_hrd_cbr");
    let shifted = hrd[30].dts.unwrap_or(hrd[30].pts) - 450;
    dts(&mut hrd, 30, shifted);
    hrd[60].bytes.extend(filler(90_000));
    let mut bare = pictures("h264_hrd_cbr");
    for au in &mut bare {
        au.bytes = without_sei(&au.bytes);
    }

    // `STD_descriptor` à `leak_valid_flag` = 0 : les octets passent de MB à EB à la date de leur `vbv_delay`.
    let mut vbv = pictures("mpeg2_vbv_cbr");
    for au in &mut vbv {
        longer_delay(&mut au.bytes, 5);
    }

    let es = std::fs::read(corpus_file("es_h264")).expect("ES");
    let big = open("t.h264", &[es, filler(5_000_000)].concat());

    vec![
        (
            stream(RATE, Codec::H264, stamps, &[]),
            &[
                "tim-pts-before-dts",
                "tim-dts-not-increasing",
                "tim-dts-without-pts",
                "tim-dts-redundant",
                "tim-pts-missing",
            ],
        ),
        (
            stream(2_000_000, Codec::H264, small, &[]),
            &["buf-au-too-large", "buf-eb-underflow", "buf-tb-not-empty"],
        ),
        (raised(early.media.as_ref()), &["buf-delay"]),
        (
            stream(4_000_000, Codec::H264, hrd, &[]),
            &["buf-cpb-underflow", "tim-hrd-dts"],
        ),
        (
            stream(4_000_000, Codec::H264, bare, &[]),
            &["buf-hrd-no-sei"],
        ),
        (
            stream(4_000_000, Codec::Mpeg2, vbv, &[0x11, 1, 0xFE]),
            &[
                "buf-eb-overflow",
                "buf-mb-underflow",
                "buf-vbv-overflow",
                "buf-vbv-rate",
            ],
        ),
        (
            raised(big.media.as_ref()),
            &["buf-estimated-underflow", "buf-no-hrd"],
        ),
    ]
}

/// Fichiers du corpus, et les règles que chacun doit lever.
const FAULTY: [(&str, &[&str]); 11] = [
    ("ts_drift_660", &["tim-margin-low"]),
    ("tr_pcr", &["buf-late", "buf-unjudged"]),
    ("mp4x_frame_rate", &["tim-cadence-drift", "tim-av-drift"]),
    ("mp4x_dts_not_increasing", &["tim-cadence-step"]),
    ("mpeg2_ml_oversize", &["buf-tb-overflow", "buf-mb-overflow"]),
    ("mpeg2_576i_closed", &["buf-mb-not-empty"]),
    (
        "h264_cpb_quarter",
        &["buf-cpb-overflow", "buf-cpb-initial-range"],
    ),
    ("h264_dpb_output_wrong", &["tim-hrd-output", "tim-hrd-pts"]),
    ("h264_pts_swapped", &["buf-dpb-overflow"]),
    ("ts_cbr25", &["buf-cpb-initial-delay"]),
    ("mpeg2_vbv_under", &["buf-vbv-underflow"]),
];

/// Le modèle seul, sur un délai alternatif nul (H.265 §D.3.2).
fn alternative_delay() -> String {
    let period = BufferingPeriod {
        nal: vec![InitialDelay {
            delay: 9_000,
            offset: 0,
        }],
        nal_alt: vec![InitialDelay::default()],
        ..BufferingPeriod::default()
    };
    let params = CpbParams {
        test: HrdTest {
            nal: true,
            index: 0,
        },
        rate: HrdRate {
            bit_rate: 90_000,
            cpb_size: 20_000,
            cbr: false,
        },
        tick: Rational::reduced(1, 25),
        delay_bits: 24,
        low_delay: false,
    };
    let mut out = Vec::new();
    let au = HrdAu {
        buffering: Some(&period),
        removal_delay: Some(0),
        output_delay: Some(0),
        ..HrdAu::default()
    };
    Cpb::new(params)
        .expect("modèle")
        .push(&au, &mut Rules(&mut out));
    assert_eq!(out, ["buf-cpb-initial-alt-range"]);
    out.remove(0)
}

struct Rules<'a>(&'a mut Vec<String>);

impl Sink for Rules<'_> {
    fn level(&mut self, _: Buf, _: i64, _: u64) {}

    fn fault(&mut self, rule: &'static EpisodeRule, _: u32, _: i64, _: i64) {
        self.0.push(rule.def.id.to_owned());
    }

    fn unjudged(&mut self, _: UnjudgedWhy, _: u32, _: i64) {}
}

/// Chaque règle du catalogue sort une fois au moins dans le rapport, avec la gravité de sa définition : les analyses
/// sont lancées ici, rien n'est cru sur parole. Un délai alternatif d'HEVC demande un `buffering_period` par
/// sous-images qu'aucun encodeur libre n'écrit : sa règle est levée par le modèle seul.
#[covers("BUF.CLEAN.01")]
#[test]
fn every_timing_rule_is_raised() {
    let rules = ma_timing::messages::RULES.iter().copied();
    let rules: BTreeMap<_, _> = rules
        .chain(ma_buffer::messages::all_rules())
        .map(|r| (r.def.id, r.severity))
        .collect();
    let mut got = BTreeSet::new();
    let mut note = |name: &str, r: &Raised, wanted: &[&str]| {
        for id in wanted {
            assert!(r.ids().contains(id), "{name} : {id} absent de {r:?}");
        }
        for (id, severity) in &r.messages {
            assert_eq!(rules.get(id.as_str()), Some(severity), "{name} : {id}");
            got.insert(id.clone());
        }
    };
    for (name, wanted) in FAULTY {
        note(name, &file(&corpus_file(name)), wanted);
    }
    for (r, wanted) in made_faults() {
        note("flux fabriqué", &r, wanted);
    }
    got.insert(alternative_delay());
    let all: BTreeSet<String> = rules.keys().map(|id| (*id).to_owned()).collect();
    let left: Vec<_> = all.difference(&got).collect();
    assert!(left.is_empty(), "jamais levées : {left:?}");
}
