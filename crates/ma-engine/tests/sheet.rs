//! Fiche vidéo (M8e) : verdicts sur le corpus fautif et sain, avant la fin de la passe, réglages et
//! lancement de la conformité.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{TestEngine, WAIT, engine_with_hooks, wait_index, wait_job, wait_state};
use ma_engine::api::{
    AnalysisKind, AnalysisWait, ApiError, ConformanceSettings, DecodeModeName, ExportFormat,
    FactName, FactUnitName, FamilyName, JobId, JobKind, JobResult, JobState, LaunchPolicy, Locale,
    MAX_PAGE, NodeValue, NotReadyReason, PassState, Reply, ReportExport, ReportFilter, ReportFrom,
    ReportRow, RequestField, RuleFamilyName, RuleFamilyState, SessionId, SessionState, Severity,
    SheetFacts, SheetRow, SheetTheme, SheetValue, UnjudgedReason, Verdict, VideoSheet,
};
use ma_engine::{Engine, TestHooks};
use ma_testkit::cut::{SourcePicture, cut_before, drop_packets, picture_map, split_heads};
use ma_testkit::tstd_mux::VIDEO_PID;
use ma_testkit::{all, corpus_file, ffmpeg_es, ffmpeg_outputs};
use ma_trace::covers;

/// Moteur au mode de décodage `mode`, conformité selon `f`.
fn engine(mode: DecodeModeName, f: impl FnOnce(&mut ConformanceSettings)) -> TestEngine {
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(move || mode)),
        ..TestHooks::default()
    });
    configure(&t, f);
    t
}

fn configure(t: &Engine, f: impl FnOnce(&mut ConformanceSettings)) {
    let mut s = t.settings();
    let mut c = s.conformance.unwrap_or_default();
    f(&mut c);
    s.conformance = Some(c);
    t.set_settings(s).expect("réglages");
}

/// Conformité à la demande.
fn on_demand() -> TestEngine {
    engine(DecodeModeName::Software, |c| c.auto = false)
}

fn open(t: &TestEngine, path: &Path) -> (SessionId, u32) {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    let file = t.session().file.expect("fichier");
    (s, file.video.expect("vidéo"))
}

fn check(t: &TestEngine, s: SessionId) {
    let end = wait_job(&t.rx, start(t, s), WAIT);
    assert_eq!(end.state, JobState::Done, "{end:?}");
}

fn start(t: &TestEngine, s: SessionId) -> JobId {
    let kinds = vec![AnalysisKind::Syntax];
    t.start_analysis(s, kinds).expect("lancement").value.jobs[0]
}

fn value<T>(
    t: &Engine,
    s: SessionId,
    r: Reply<T>,
    unwrap: fn(JobResult) -> Option<T>,
) -> Result<T, ApiError> {
    let job = match r {
        Reply::Ready { value, .. } => return Ok(value),
        Reply::Deferred { job, .. } => job,
    };
    let deadline = Instant::now() + WAIT;
    loop {
        match t.job_result(s, job) {
            Err(ApiError::NotReady {
                reason: NotReadyReason::JobRunning,
            }) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
            r => return r.map(|a| unwrap(a.value).expect("résultat d'une autre requête")),
        }
    }
}

fn sheet_of(t: &Engine, s: SessionId, video: u32, seq: u32) -> VideoSheet {
    let r = t.video_sheet(s, video, seq).expect("fiche");
    value(t, s, r, JobResult::into_video_sheet).expect("fiche")
}

fn row(sheet: &VideoSheet, fact: FactName) -> &SheetRow {
    let found = sheet.rows.iter().find(|r| r.fact == fact);
    found.unwrap_or_else(|| panic!("ligne {fact:?} absente"))
}

fn report(t: &Engine, s: SessionId) -> Vec<ReportRow> {
    let f = ReportFilter::default();
    let r = t.report_page(s, f, ReportFrom::Start, MAX_PAGE);
    value(t, s, r.expect("rapport"), JobResult::into_report_page)
        .expect("rapport")
        .rows
}

fn no_syntax_job(t: &Engine, s: SessionId) -> bool {
    let all = t.analyses(s).expect("analyses").value.analyses;
    let syntax = all.iter().find(|a| a.kind == AnalysisKind::Syntax);
    syntax.expect("disponible").current.is_none()
}

fn wait_pass(t: &Engine, s: SessionId, video: u32, state: PassState) -> VideoSheet {
    let deadline = Instant::now() + WAIT;
    loop {
        let sheet = sheet_of(t, s, video, 0);
        if sheet.pass == state {
            return sheet;
        }
        assert!(Instant::now() < deadline, "{:?}", sheet.pass);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Une image au début perdu rend la fiche moins sûre, et la fiche dit pourquoi ; coupée par le début de la
/// capture, elle est dite et n'empêche rien (décision R16 du porteur).
#[covers("LOST.ANA.01")]
#[test]
fn not_green_with_a_lost_picture() {
    let t = on_demand();
    let dir = tempfile::tempdir().unwrap();
    let bytes = std::fs::read(corpus_file("h264_720p_nob")).unwrap();
    let ts = split_heads(&bytes, VIDEO_PID);
    let map = picture_map(&ts, VIDEO_PID);
    let sheet = |name: &str, ts: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, ts).unwrap();
        let (s, video) = open(&t, &path);
        check(&t, s);
        wait_pass(&t, s, video, PassState::Done)
    };
    let ok = |s: &VideoSheet| s.rows.iter().filter(|r| r.verdict == Verdict::Ok).count();
    let has = |s: &VideoSheet, why| s.unjudged.iter().flatten().any(|u| u.why == why);
    let long = |p: &&SourcePicture| p.packets.len() > 3;

    let intact = sheet("intact.ts", &ts);
    let at = map[map.len() / 8..].iter().find(long).unwrap().packets[2];
    let started = sheet("started.ts", &cut_before(&ts, at));
    assert!(has(&started, UnjudgedReason::CaptureStart), "{started:#?}");
    assert!(!has(&started, UnjudgedReason::StartLost));
    assert_eq!(ok(&started), ok(&intact), "{started:#?}");

    let lost = map[map.len() / 2..].iter().find(long).unwrap();
    let lost = sheet("lost.ts", &drop_packets(&ts, &lost.packets[1..=2]));
    assert!(has(&lost, UnjudgedReason::StartLost), "{lost:#?}");
    assert!(ok(&lost) < ok(&intact), "{lost:#?}");
    let level = row(&lost, FactName::Level);
    assert_eq!(level.verdict, Verdict::NotApplicable);
    let said = |u: &ma_engine::api::UnjudgedRule| u.why == UnjudgedReason::StartLost && u.partial;
    assert!(level.unjudged.iter().any(said), "{level:#?}");
}

/// Lignes attendues en faute, par fichier fautif.
fn at_fault(rule: &str) -> &'static [FactName] {
    match rule {
        "vid-level-hrd-rate" => &[FactName::Bitrate, FactName::Level],
        "vid-level-rate" => &[FactName::FrameRate, FactName::Level],
        "vid-level-size" => &[FactName::Size, FactName::Level],
        "vid-profile-tool" => &[FactName::Profile],
        "vid-output-pts-order" | "vid-output-duplicate-poc" => &[FactName::OutputOrder],
        "vid-sys-aud" | "vid-order-aud" => &[FactName::Delimiters],
        "vid-hdr-fall-over-cll" => &[FactName::ContentLight],
        _ => &[],
    }
}

/// Chaque fichier du corpus de conformité : un défaut attendu est sur sa ligne, avec son message ; un
/// fichier sain n'a aucune ligne en faute ; les compteurs sont ceux du rapport.
#[covers("SHEET.VERDICT.01", "VCONF.CLEAN.01")]
#[test]
fn sheet_follows_the_corpus() {
    let t = on_demand();
    let (mut clean, mut sick) = (0, 0);
    let files = all();
    for e in files
        .iter()
        .filter(|e| !e.big && (e.clean || !e.conf_expects().is_empty()))
    {
        let name = &e.name;
        let (s, video) = open(&t, &corpus_file(name));
        check(&t, s);
        let sheet = sheet_of(&t, s, video, 0);
        assert_eq!(sheet.pass, PassState::Done, "{name}");
        assert_eq!(sheet.wait, None, "{name}");
        let of = |v: Verdict| sheet.rows.iter().filter(move |r| r.verdict == v);
        assert_eq!(of(Verdict::Pending).count(), 0, "{name}");
        assert!(of(Verdict::Ok).count() > 0, "{name} : {:#?}", sheet.rows);
        // Rien n'est conforme sans avoir été jugé en entier.
        for r in of(Verdict::Ok) {
            let mut all = r.unjudged.iter();
            assert!(
                all.all(|u| u.why == UnjudgedReason::NoDescriptor),
                "{name} : {r:?}"
            );
        }
        assert!(sheet.rows.is_sorted_by_key(|r| r.theme), "{name}");
        let faults = of(Verdict::Error).chain(of(Verdict::Warning));
        let faults: Vec<FactName> = faults.map(|r| r.fact).collect();
        let rows = report(&t, s);
        let of_rule = |r: &&ReportRow| {
            r.family == FamilyName::Video && r.description.id.starts_with("vid-") && {
                let sub = r.sub_family.as_str();
                !matches!(sub, "index" | "mp4" | "pass")
            }
        };
        if e.clean {
            assert_eq!(faults, [], "{name}");
            assert_eq!((sheet.errors, sheet.warnings), (0, 0), "{name}");
            clean += 1;
            continue;
        }
        for x in e.conf_expects() {
            for fact in at_fault(&x.id) {
                assert!(faults.contains(fact), "{name} : {fact:?} parmi {faults:?}");
                let r = row(&sheet, *fact);
                let first = r.first_message.expect("message");
                assert!(
                    rows.iter()
                        .any(|m| m.seq == first && m.description.id.starts_with("vid-")),
                    "{name} : {r:?}"
                );
            }
        }
        if t.session().file.expect("fichier").videos.len() == 1 {
            let count = |sev| {
                rows.iter()
                    .filter(of_rule)
                    .filter(move |r| r.severity == sev)
            };
            assert_eq!(
                (sheet.errors, sheet.warnings),
                (
                    count(Severity::Error).count() as u64,
                    count(Severity::Warning).count() as u64
                ),
                "{name}"
            );
        }
        sick += 1;
    }
    assert!(clean >= 20 && sick >= 15, "{clean} {sick}");
}

/// Valeurs, champs codés et cible d'un flux HEVC HDR10.
#[covers("SHEET.VERDICT.01")]
#[test]
fn values_come_with_their_fields() {
    let t = on_demand();
    let (s, video) = open(&t, &corpus_file("hevc_hdr10"));
    check(&t, s);
    let sheet = sheet_of(&t, s, video, 0);
    assert_eq!(sheet.facts, SheetFacts::Sure);
    let size = row(&sheet, FactName::Size);
    assert_eq!(size.theme, SheetTheme::Image);
    assert!(matches!(
        size.value,
        SheetValue::Size {
            width: 1280,
            height: 720,
            one_field: false,
            ..
        }
    ));
    assert_eq!(size.raw[0].name, "pic_width_in_luma_samples");
    assert_eq!(size.raw[0].value, NodeValue::U { value: 1280 });
    let target = size.target.as_ref().expect("cible");
    assert_eq!(target.kind, FactUnitName::Sps);
    assert_eq!(target.field, "pic_width_in_luma_samples");

    let transfer = row(&sheet, FactName::Transfer);
    assert!(
        matches!(
            &transfer.value,
            SheetValue::Colour {
                code: 16,
                name: Some(_),
                ..
            }
        ),
        "{transfer:?}"
    );
    let light = row(&sheet, FactName::ContentLight);
    assert_eq!(
        light.value,
        SheetValue::ContentLight {
            max_cll: Some(1000),
            max_fall: Some(400)
        }
    );
    let target = light.target.as_ref().expect("cible");
    assert_eq!((target.kind, target.id), (FactUnitName::Sei, 144));
    // Chaque cible existe dans la vue brute de son image.
    let frame = t.syntax_frame(s, video, target.decode_idx).expect("arbres");
    let frame = value(&t, s, frame, JobResult::into_syntax_frame).expect("arbres");
    for r in sheet.rows.iter().filter(|r| r.target.is_some()) {
        let field = &r.target.as_ref().expect("cible").field;
        let named =
            |nodes: &[ma_engine::api::SyntaxNodeView]| nodes.iter().any(|n| n.name == *field);
        assert!(
            frame
                .active
                .iter()
                .flat_map(|p| &p.trees)
                .any(|p| named(&p.tree.nodes))
                || frame.units.iter().any(|u| named(&u.tree.nodes)),
            "{field}"
        );
        assert_eq!(r.raw[0].name, *field);
    }
    // Mesures : un point d'accès par seconde.
    assert_eq!(
        row(&sheet, FactName::RapInterval).value,
        SheetValue::RapInterval {
            max: 90_000,
            mean: Some(90_000)
        }
    );
    assert!(matches!(
        row(&sheet, FactName::Bitrate).value,
        SheetValue::Bitrate {
            measured_max: Some(_),
            ..
        }
    ));
}

/// HEVC codé en champs : la taille est celle d'un champ.
#[covers("SHEET.VERDICT.01")]
#[test]
fn coded_fields_are_said() {
    let t = on_demand();
    let (s, video) = open(&t, &corpus_file("hevc_interlaced_fields"));
    let sheet = sheet_of(&t, s, video, 0);
    assert!(matches!(
        row(&sheet, FactName::Size).value,
        SheetValue::Size {
            one_field: true,
            ..
        }
    ));
}

/// Fichier long dont les paramètres sont fautifs (HRD au-delà du niveau).
fn long_file(dir: &Path) -> PathBuf {
    let es = ffmpeg_es(&corpus_file("h264_level_rate"));
    let path = dir.join("long.h264");
    let n = 48 * 1024 * 1024 / es.len() + 1;
    std::fs::write(&path, es.repeat(n)).expect("fichier");
    path
}

/// La fiche se remplit avant la fin : ce que disent les paramètres est jugé, le reste attend ; annulée, la
/// passe garde ce qu'elle a dit, et rien d'autre n'est conforme.
#[covers("SHEET.VERDICT.01", "VCONF.RUN.01")]
#[test]
fn sheet_before_pass_end() {
    let dir = tempfile::tempdir().expect("dossier");
    let t = on_demand();
    let (s, video) = open(&t, &long_file(dir.path()));
    let job = start(&t, s);
    let deadline = Instant::now() + WAIT;
    let seen = loop {
        assert!(Instant::now() < deadline);
        let sheet = sheet_of(&t, s, video, 0);
        assert_ne!(sheet.pass, PassState::Done, "passe finie avant la fiche");
        // L'état est relevé avant la base : une faute peut se lire avant que ses paramètres soient dits jugés.
        if row(&sheet, FactName::Size).verdict != Verdict::Pending {
            break sheet;
        }
    };
    let partial = |sheet: &VideoSheet| {
        assert_eq!(row(sheet, FactName::Level).verdict, Verdict::Error);
        // Le SPS seul la juge.
        assert_eq!(row(sheet, FactName::Size).verdict, Verdict::Ok);
        for fact in [
            FactName::OutputOrder,
            FactName::Chroma,
            FactName::RapInterval,
        ] {
            assert_eq!(row(sheet, fact).verdict, Verdict::Pending, "{fact:?}");
        }
    };
    assert!(matches!(seen.pass, PassState::Running { percent } if percent < 100));
    partial(&seen);
    let asked = Instant::now();
    t.cancel_job(s, job).expect("annulation");
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Cancelled);
    let took = asked.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
    let sheet = sheet_of(&t, s, video, 0);
    assert!(matches!(sheet.pass, PassState::Cancelled { percent } if percent < 100));
    partial(&sheet);
    // Relancée, elle va au bout ; la fiche ne montre plus rien de la passe précédente.
    let job = start(&t, s);
    let again = sheet_of(&t, s, video, 0).pass;
    assert!(
        matches!(again, PassState::Waiting | PassState::Running { .. }),
        "{again:?}"
    );
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    let sheet = sheet_of(&t, s, video, 0);
    assert_eq!(sheet.pass, PassState::Done);
    assert!(sheet.rows.iter().all(|r| r.verdict != Verdict::Pending));
}

/// Décodage logiciel et réglage par défaut : la conformité part seule après l'indexation.
#[covers("VCONF.RUN.01")]
#[test]
fn auto_launch_after_index() {
    for name in ["h264_level_rate", "conf_level"] {
        let t = engine(DecodeModeName::Software, |_| ());
        let (s, video) = open(&t, &corpus_file(name));
        let sheet = wait_pass(&t, s, video, PassState::Done);
        assert_eq!(row(&sheet, FactName::Bitrate).verdict, Verdict::Error);
    }
}

/// `conformance.auto` coupé : rien ne part en décodage logiciel, la syntaxe seule en matériel ; la fiche
/// dit pourquoi, et une demande juge.
#[covers("VCONF.RUN.01")]
#[test]
fn auto_off_no_job() {
    let auto = |c: &mut ConformanceSettings| c.auto = false;
    let t = engine(DecodeModeName::Software, auto);
    let (s, video) = open(&t, &corpus_file("h264_level_rate"));
    let sheet = wait_pass(&t, s, video, PassState::Off);
    assert_eq!(sheet.wait, Some(AnalysisWait::ConformanceOff));
    assert!(no_syntax_job(&t, s));
    // Les faits sont là, aucun n'est jugé.
    assert_ne!(sheet.rows, []);
    let judged =
        |r: &SheetRow| matches!(r.verdict, Verdict::Ok | Verdict::Warning | Verdict::Error);
    assert!(!sheet.rows.iter().any(judged));
    check(&t, s);
    let sheet = wait_pass(&t, s, video, PassState::Done);
    assert_eq!(row(&sheet, FactName::Level).verdict, Verdict::Error);

    let t = engine(DecodeModeName::Hardware, auto);
    let (s, video) = open(&t, &corpus_file("h264_level_rate"));
    let deadline = Instant::now() + WAIT;
    while no_syntax_job(&t, s) {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let sheet = wait_pass(&t, s, video, PassState::Off);
    assert_eq!(sheet.wait, Some(AnalysisWait::ConformanceOff));
    assert_eq!((sheet.errors, sheet.warnings), (0, 0));
}

/// `OnDemand` l'emporte sur `conformance.auto`.
#[covers("VCONF.RUN.01")]
#[test]
fn on_demand_policy_wins() {
    let t = engine(DecodeModeName::Hardware, |c| assert!(c.auto));
    let mut st = t.settings();
    st.analysis.launch = LaunchPolicy::OnDemand;
    t.set_settings(st).expect("réglages");
    let (s, video) = open(&t, &corpus_file("h264_level_rate"));
    let sheet = wait_pass(&t, s, video, PassState::Off);
    assert_eq!(sheet.wait, Some(AnalysisWait::OnDemand));
    assert!(no_syntax_job(&t, s));
}

/// La fiche dit les règles du contrôle qui a tourné, pas celles des réglages du moment ; en TS seulement,
/// Systèmes et DVB. Sans contrôle, rien.
#[covers("UI.CONF.SET.01")]
#[test]
fn sheet_keeps_the_rules_of_its_check() {
    use RuleFamilyName::{Dvb, Hdr, Level, Order, Output, Profile, Systems};
    let t = engine(DecodeModeName::Software, |c| {
        c.auto = false;
        c.hdr = false;
    });
    for (file, families) in [
        (
            "h264_level_rate",
            &[Order, Profile, Level, Output, Systems, Dvb, Hdr][..],
        ),
        ("mp4_h264_aac", &[Order, Profile, Level, Output, Hdr][..]),
        // MPEG-2 : ni règle HDR, ni AUD, ni descripteur jugé.
        (
            "mpeg2_576i_closed",
            &[Order, Profile, Level, Output, Dvb][..],
        ),
    ] {
        configure(&t, |c| c.level = true);
        let (s, video) = open(&t, &corpus_file(file));
        assert_eq!(sheet_of(&t, s, video, 0).rules, None);
        check(&t, s);
        let state = |level: bool| -> Vec<RuleFamilyState> {
            let on = |f| !matches!(f, Dvb | Hdr) && (level || f != Level);
            (families.iter())
                .map(|&family| RuleFamilyState {
                    family,
                    on: on(family),
                })
                .collect()
        };
        assert_eq!(sheet_of(&t, s, video, 0).rules, Some(state(true)));
        configure(&t, |c| c.level = false);
        assert_eq!(sheet_of(&t, s, video, 0).rules, Some(state(true)));
        check(&t, s);
        assert_eq!(sheet_of(&t, s, video, 0).rules, Some(state(false)));
    }
}

/// Toutes les règles coupées : la fiche le dit, et une demande ne juge que la syntaxe.
#[covers("VCONF.RUN.01", "SHEET.VERDICT.01")]
#[test]
fn without_any_rule() {
    let t = engine(DecodeModeName::Software, |c| {
        *c = ConformanceSettings {
            auto: false,
            order: false,
            profile: false,
            level: false,
            output: false,
            systems: false,
            dvb: false,
            hdr: false,
        };
    });
    let (s, video) = open(&t, &corpus_file("h264_level_rate"));
    for asked in [false, true] {
        if asked {
            check(&t, s);
        }
        let sheet = sheet_of(&t, s, video, 0);
        assert_eq!(sheet.pass, PassState::Off);
        assert_eq!(sheet.wait, Some(AnalysisWait::NoRule));
        assert!(sheet.rows.iter().all(|r| r.verdict != Verdict::Ok));
        assert_eq!((sheet.errors, sheet.warnings), (0, 0));
    }
}

/// Toutes les règles coupées, lancement automatique gardé : la syntaxe seule suit la table des modes de
/// décodage, comme avec `auto` coupé.
#[covers("VCONF.RUN.01")]
#[test]
fn auto_without_any_rule() {
    let none = |c: &mut ConformanceSettings| {
        c.order = false;
        c.profile = false;
        c.level = false;
        c.output = false;
        c.systems = false;
        c.hdr = false;
        assert!(c.auto && !c.dvb);
    };
    for (mode, launched) in [
        (DecodeModeName::Software, false),
        (DecodeModeName::Hardware, true),
    ] {
        let t = engine(mode, none);
        let (s, video) = open(&t, &corpus_file("h264_level_rate"));
        let deadline = Instant::now() + WAIT;
        let syntax = loop {
            let all = t.analyses(s).expect("analyses").value.analyses;
            let a = all.into_iter().find(|a| a.kind == AnalysisKind::Syntax);
            let a = a.expect("disponible");
            if a.auto.is_some() {
                break a;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(syntax.auto, Some(launched), "{mode:?}");
        assert_eq!(syntax.current.is_some(), launched, "{mode:?}");
        let wait = (!launched).then_some(AnalysisWait::NoRule);
        assert_eq!(syntax.wait, wait, "{mode:?}");
        let sheet = wait_pass(&t, s, video, PassState::Off);
        assert_eq!(sheet.wait, Some(AnalysisWait::NoRule));
    }
}

/// Rien ne partira : la fiche le dit, et pourquoi, sans attendre la fin de l'indexation.
#[covers("VCONF.RUN.01", "SHEET.VERDICT.01")]
#[test]
fn waiting_is_never_promised_in_vain() {
    let dir = tempfile::tempdir().expect("dossier");
    let path = long_file(dir.path());
    for (policy, auto, why) in [
        (LaunchPolicy::OnDemand, true, AnalysisWait::OnDemand),
        (LaunchPolicy::Auto, false, AnalysisWait::ConformanceOff),
    ] {
        let t = engine(DecodeModeName::Software, |c| c.auto = auto);
        let mut st = t.settings();
        st.analysis.launch = policy;
        t.set_settings(st).expect("réglages");
        let s = t.open(&path, None);
        assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
        let complete = || t.session().file.expect("fichier").index.complete;
        let mut early = 0;
        while !complete() {
            let Some(video) = t.session().file.expect("fichier").video else {
                continue;
            };
            let sheet = t
                .video_sheet(s, video, 0)
                .and_then(|r| value(&t, s, r, JobResult::into_video_sheet));
            if let Ok(sheet) = sheet {
                assert_eq!((sheet.pass, sheet.wait), (PassState::Off, Some(why)));
                early += u32::from(!complete());
            }
        }
        assert!(early > 0, "{policy:?}");
    }
}

/// Règles toutes coupées à l'ouverture puis réactivées : la fiche ne dit plus qu'elles sont coupées, et le
/// contrôle qu'elle propose juge.
#[covers("VCONF.RUN.01", "SHEET.VERDICT.01")]
#[test]
fn rules_turned_on_again_can_be_launched() {
    let all = |c: &mut ConformanceSettings, on| {
        c.order = on;
        c.profile = on;
        c.level = on;
        c.output = on;
        c.systems = on;
        c.hdr = on;
    };
    let t = engine(DecodeModeName::Software, |c| all(c, false));
    let (s, video) = open(&t, &corpus_file("h264_level_rate"));
    // La décision d'ouverture est prise et gardée.
    let deadline = Instant::now() + WAIT;
    loop {
        let all = t.analyses(s).expect("analyses").value.analyses;
        let syntax = all.iter().find(|a| a.kind == AnalysisKind::Syntax);
        if syntax.expect("disponible").wait == Some(AnalysisWait::NoRule) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(sheet_of(&t, s, video, 0).wait, Some(AnalysisWait::NoRule));
    configure(&t, |c| all(c, true));
    let sheet = sheet_of(&t, s, video, 0);
    assert_eq!(sheet.pass, PassState::Off);
    assert_eq!(sheet.wait, Some(AnalysisWait::ConformanceOff));
    check(&t, s);
    let sheet = wait_pass(&t, s, video, PassState::Done);
    assert_eq!(row(&sheet, FactName::Level).verdict, Verdict::Error);
}

/// Contrôle demandé pendant l'indexation, puis indexation annulée : il ne peut plus partir, la fiche ne
/// propose pas de le relancer.
#[covers("VCONF.RUN.01", "SHEET.VERDICT.01")]
#[test]
fn a_check_held_by_a_stopped_index_is_impossible() {
    let dir = tempfile::tempdir().expect("dossier");
    let t = on_demand();
    let s = t.open(&long_file(dir.path()), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let job = start(&t, s);
    let file = || t.session().file.expect("fichier");
    let deadline = Instant::now() + WAIT;
    let video = loop {
        assert!(Instant::now() < deadline);
        let Some(video) = file().video else { continue };
        let sheet = t
            .video_sheet(s, video, 0)
            .and_then(|r| value(&t, s, r, JobResult::into_video_sheet));
        if let Ok(sheet) = sheet {
            assert_eq!(sheet.pass, PassState::Waiting);
            break video;
        }
    };
    let jobs = t.jobs(s).expect("tâches").value.jobs;
    let index = jobs.iter().find(|j| j.kind == JobKind::Index);
    t.cancel_job(s, index.expect("indexation").job)
        .expect("annulation");
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Cancelled);
    assert!(
        !file().index.complete,
        "indexation finie avant l'annulation"
    );
    let sheet = sheet_of(&t, s, video, 0);
    assert_eq!(sheet.pass, PassState::Off);
    assert_eq!(sheet.wait, Some(AnalysisWait::IndexIncomplete));
}

/// Les règles DVB s'activent à la main et valent pour le contrôle suivant ; la fiche garde ce que dit celui
/// qui a tourné.
#[covers("VCONF.DVB.01", "SHEET.VERDICT.01")]
#[test]
fn dvb_setting_applies_next_pass() {
    let t = on_demand();
    let (s, video) = open(&t, &corpus_file("ts_rap_6s"));
    check(&t, s);
    let off = |sheet: &VideoSheet| {
        let r = row(sheet, FactName::RapInterval);
        assert_eq!(r.verdict, Verdict::NotApplicable);
        assert!(r.unjudged.iter().all(|u| u.why == UnjudgedReason::Disabled));
        assert_ne!(r.unjudged, []);
        // L'intervalle, lui, est mesuré.
        assert!(matches!(r.value, SheetValue::RapInterval { max, .. } if max > 450_000));
    };
    off(&sheet_of(&t, s, video, 0));
    configure(&t, |c| c.dvb = true);
    off(&sheet_of(&t, s, video, 0));
    check(&t, s);
    let sheet = sheet_of(&t, s, video, 0);
    let r = row(&sheet, FactName::RapInterval);
    assert_eq!(r.verdict, Verdict::Error, "{r:?}");
    configure(&t, |c| c.dvb = false);
    check(&t, s);
    off(&sheet_of(&t, s, video, 0));
}

/// Images annoncées mais pas encore en base : la séquence n'est pas inconnue, elle n'est pas prête.
#[covers("SHEET.VERDICT.01")]
#[test]
fn sheet_before_the_first_commit_is_not_ready() {
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        store_options: Some(Arc::new(|o| o.commit_delay = Duration::from_secs(1))),
        ..TestHooks::default()
    });
    let s = t.open(&corpus_file("ts_ref"), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let video = t.session().file.expect("fichier").video.expect("vidéo");
    let early = t
        .video_sheet(s, video, 0)
        .and_then(|r| value(&t, s, r, JobResult::into_video_sheet));
    assert_eq!(
        early.err(),
        Some(ApiError::NotReady {
            reason: NotReadyReason::NotCommitted
        })
    );
    wait_index(&t, &t.rx);
    assert_ne!(sheet_of(&t, s, video, 0).rows, []);
}

/// Flux sans aucun SPS, index fini : la fiche n'est pas « pas prête », elle ne le sera jamais.
#[covers("SHEET.VERDICT.01")]
#[test]
fn a_stream_without_sps_is_not_waited_for() {
    let mut ts = std::fs::read(corpus_file("h264_720p_closed")).unwrap();
    let mut lost = 0;
    for i in 3..ts.len() {
        if ts[i - 3..=i] == [0, 0, 1, 0x67] {
            // nal_unit_type 24, non spécifié : l'unité est ignorée.
            ts[i] = 0x78;
            lost += 1;
        }
    }
    assert!(lost > 0);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("no_sps.ts");
    std::fs::write(&path, ts).unwrap();
    let t = on_demand();
    let (s, video) = open(&t, &path);
    let file = t.session().file.expect("fichier");
    assert!(file.videos[0].published > 0);
    let r = t.video_sequences(s, video).expect("séquences");
    let all = value(&t, s, r, JobResult::into_video_sequences).expect("séquences");
    assert_eq!(all.sequences, []);
    let refused = t
        .video_sheet(s, video, 0)
        .and_then(|r| value(&t, s, r, JobResult::into_video_sheet));
    assert_eq!(
        refused.err(),
        Some(ApiError::InvalidRequest {
            field: RequestField::Sequence
        })
    );
}

/// Séquences, et demandes refusées.
#[covers("SHEET.VERDICT.01")]
#[test]
fn sequences_are_listed() {
    let t = on_demand();
    let (s, video) = open(&t, &corpus_file("h264_two_sequences"));
    let r = t.video_sequences(s, video).expect("séquences");
    let all = value(&t, s, r, JobResult::into_video_sequences).expect("séquences");
    assert_eq!((all.video, all.truncated), (video, false));
    let [one, two] = all.sequences[..] else {
        panic!("{all:?}");
    };
    assert_eq!((one.index, one.first, two.index), (0, 0, 1));
    assert_eq!(one.last + 1, two.first);
    let sizes = [0, 1].map(|n| {
        row(&sheet_of(&t, s, video, n), FactName::Size)
            .value
            .clone()
    });
    assert_ne!(sizes[0], sizes[1]);
    let refused = t
        .video_sheet(s, video, 2)
        .and_then(|r| value(&t, s, r, JobResult::into_video_sheet));
    assert_eq!(
        refused,
        Err(ApiError::InvalidRequest {
            field: RequestField::Sequence
        })
    );
    assert_eq!(
        t.video_sheet(s, 9_999, 0).err(),
        Some(ApiError::UnknownVideo { video: 9_999 })
    );
}

/// MP4 à deux vidéos : chaque message est situé dans la sienne, et chaque fiche ne compte que les siens.
#[covers("RPT.VIDEO.01")]
#[test]
fn two_videos_mp4_located() {
    let dir = tempfile::tempdir().expect("dossier");
    let (sick, clean) = (corpus_file("h264_level_rate"), corpus_file("hevc_hdr10"));
    let args = [
        "-i",
        clean.to_str().expect("chemin"),
        "-i",
        sick.to_str().expect("chemin"),
        "-map",
        "0:v",
        "-map",
        "1:v",
        "-c",
        "copy",
        "two.mp4",
    ];
    let (_, bytes) = ffmpeg_outputs(&args).remove(0);
    let path = dir.path().join("two.mp4");
    std::fs::write(&path, bytes).expect("fichier");
    let t = on_demand();
    let (s, first) = open(&t, &path);
    let videos: Vec<u32> = t
        .session()
        .file
        .expect("fichier")
        .videos
        .iter()
        .map(|v| v.video)
        .collect();
    let [_, second] = videos[..] else {
        panic!("{videos:?}");
    };
    // Rien n'est jugé, et cela se dit : par vidéo, et dans l'export.
    let checks = || (t.analyses(s).expect("analyses").value.videos).expect("vidéos");
    let state: Vec<_> = (checks().into_iter())
        .map(|c| (c.video, c.pass, c.wait, c.unjudged))
        .collect();
    let off = |v| (v, PassState::Off, Some(AnalysisWait::ConformanceOff), None);
    assert_eq!(state, [off(first), off(second)]);
    let out = dir.path().join("export.txt");
    let text = text_export(&t, s, &out);
    let said = |v: u32| {
        format!(
            "Contrôle de conformité vidéo (piste {v})\u{a0}: pas fait (il se lance à la demande)"
        )
    };
    assert!(
        text.contains(&said(first)) && text.contains(&said(second)),
        "{text}"
    );

    check(&t, s);
    // La vidéo saine est jugée en entier sans être choisie.
    let all = checks();
    assert!(all.iter().all(|c| c.pass == PassState::Done), "{all:?}");
    assert_eq!(all[0].unjudged, Some(vec![]));
    assert_eq!(sheet_of(&t, s, first, 0).unjudged, Some(vec![]));
    let text = text_export(&t, s, &out);
    assert!(!text.contains("Contrôle de conformité vidéo"), "{text}");
    let line = (text.lines())
        .find(|l| l.starts_with("Erreur\tVidéo"))
        .expect("faute");
    assert!(line.contains(&format!(" (piste {second})\t")), "{line}");
    let rows = report(&t, s);
    let found: Vec<_> = rows
        .iter()
        .filter(|r| r.description.id == "vid-level-hrd-rate")
        .collect();
    assert_eq!(found.len(), 1, "{rows:#?}");
    assert_eq!(found[0].frame.map(|f| f.video), Some(second));
    let of = |v| sheet_of(&t, s, v, 0);
    assert_eq!((of(first).errors, of(second).errors), (0, 1));
    assert_eq!(row(&of(second), FactName::Level).verdict, Verdict::Error);
    // Choisir l'autre vidéo ne déplace pas un message qui a la sienne.
    t.select_video(s, second).expect("vidéo");
    let again = report(&t, s);
    let again = again.iter().find(|r| r.seq == found[0].seq);
    assert_eq!(again.expect("message").frame, found[0].frame);
}

fn text_export(t: &TestEngine, s: SessionId, path: &Path) -> String {
    let req = ReportExport {
        path: path.to_str().expect("chemin").to_owned(),
        format: ExportFormat::Text,
        filter: ReportFilter::default(),
        lang: Some(Locale::Fr),
    };
    let job = t.export_report(s, req).expect("export").value.job;
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    std::fs::read_to_string(path).expect("export")
}

/// La vidéo choisie est contrôlée ensuite, avant celles qui la précèdent dans le fichier.
#[covers("VCONF.RUN.01")]
#[test]
fn chosen_video_is_next() {
    let dir = tempfile::tempdir().expect("dossier");
    let sick = corpus_file("conf_level");
    let sick = sick.to_str().expect("chemin");
    let args = [
        "-stream_loop",
        "150",
        "-i",
        sick,
        "-map",
        "0:v",
        "-map",
        "0:v",
        "-map",
        "0:v",
        "-c",
        "copy",
        "three.mp4",
    ];
    let (_, bytes) = ffmpeg_outputs(&args).remove(0);
    let path = dir.path().join("three.mp4");
    std::fs::write(&path, bytes).expect("fichier");
    let t = on_demand();
    let (s, first) = open(&t, &path);
    let file = t.session().file.expect("fichier");
    let videos: Vec<u32> = file.videos.iter().map(|v| v.video).collect();
    let [one, two, three] = videos[..] else {
        panic!("{videos:?}");
    };
    assert_eq!(one, first);
    let job = start(&t, s);
    let deadline = Instant::now() + WAIT;
    while !matches!(sheet_of(&t, s, one, 0).pass, PassState::Running { .. }) {
        assert!(Instant::now() < deadline);
    }
    t.select_video(s, three).expect("vidéo choisie");
    // Dès que la 3e est faite, la 2e n'a pas fini.
    loop {
        assert!(Instant::now() < deadline);
        let before = sheet_of(&t, s, two, 0).pass;
        if sheet_of(&t, s, three, 0).pass == PassState::Done {
            assert_ne!(before, PassState::Done);
            break;
        }
        assert_ne!(before, PassState::Done, "la 2e a été faite avant la 3e");
    }
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    assert_eq!(sheet_of(&t, s, two, 0).pass, PassState::Done);
}
