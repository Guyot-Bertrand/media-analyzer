//! API du rapport (RPT.TABLE.01) : six colonnes, pages par rang ou par curseur, filtres dont
//! « sans PID », compteurs et groupes des analyses courantes, image d'un message (RPT.NAV.01,
//! côté moteur), messages d'une image, recherche dans la langue des réglages.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::{
    TestEngine, WAIT, analyses_on_demand, engine_with_ffmpeg, engine_with_hooks, wait_index,
    wait_job, wait_state,
};
use ma_engine::api::{
    AnalysisKind, ApiError, Event, FamilyName, FrameRef, JobInfo, JobKind, JobResult, JobState,
    Language, MAX_PAGE, NotReadyReason, ParamValue, PidFilter, Reply, ReportCounts, ReportFilter,
    ReportFrom, ReportGroup, ReportPage, ReportRow, RequestField, SessionId, SessionState,
    Severity, TrIndicatorCode,
};
use ma_engine::{Engine, TestHooks};
use ma_store::ReadLane;
use ma_testkit::{corpus_file, manifest};
use ma_trace::covers;

fn open_indexed(t: &TestEngine, name: &str) -> SessionId {
    let s = t.open(&corpus_file(name), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    s
}

/// Lance les analyses `kinds` et attend leur fin (`Done`).
fn analyse(t: &TestEngine, s: SessionId, kinds: &[AnalysisKind]) {
    let jobs = t
        .start_analysis(s, kinds.to_vec())
        .expect("lancement")
        .value
        .jobs;
    for job in jobs {
        let end = wait_job(&t.rx, job, WAIT * 2);
        assert_eq!(end.state, JobState::Done, "{end:?}");
    }
    // L'analyse du timing part seule après l'indexation : finie aussi, le rapport ne change plus.
    let deadline = Instant::now() + WAIT;
    let live = |j: &JobInfo| matches!(j.state, JobState::Pending | JobState::Running);
    while t.jobs(s).expect("tâches").value.jobs.iter().any(live) {
        assert!(Instant::now() < deadline, "tâches sans fin");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Valeur d'une réponse, en prenant le résultat d'une réponse différée.
fn value<T>(
    t: &Engine,
    s: SessionId,
    r: Result<Reply<T>, ApiError>,
    unwrap: fn(JobResult) -> Option<T>,
) -> T {
    match r.expect("requête") {
        Reply::Ready { session, value } => {
            assert_eq!(session, s);
            value
        }
        Reply::Deferred { session, job } => {
            assert_eq!(session, s);
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(s, job) {
                    Err(ApiError::NotReady {
                        reason: NotReadyReason::JobRunning,
                    }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(a) => {
                        assert_eq!(a.session, s);
                        return unwrap(a.value).expect("résultat d'une autre requête");
                    }
                    Err(e) => panic!("résultat différé : {e:?}"),
                }
            }
        }
    }
}

fn page(t: &Engine, s: SessionId, f: &ReportFilter, from: ReportFrom, limit: u32) -> ReportPage {
    value(
        t,
        s,
        t.report_page(s, f.clone(), from, limit),
        JobResult::into_report_page,
    )
}

fn counts(t: &Engine, s: SessionId, f: &ReportFilter) -> ReportCounts {
    value(
        t,
        s,
        t.report_counts(s, f.clone()),
        JobResult::into_report_counts,
    )
}

fn groups(t: &Engine, s: SessionId, f: &ReportFilter) -> Vec<ReportGroup> {
    let g = value(
        t,
        s,
        t.report_groups(s, f.clone()),
        JobResult::into_report_groups,
    );
    assert!(!g.truncated, "moins de MAX_GROUPS groupes");
    assert_eq!(g.runs, counts(t, s, f).runs, "mêmes analyses");
    g.groups
}

fn target(t: &Engine, s: SessionId, seq: u64) -> Option<FrameRef> {
    value(t, s, t.report_target(s, seq), JobResult::into_report_target)
}

/// Toutes les lignes sous `f`, page après page par curseur.
fn all_rows(t: &Engine, s: SessionId, f: &ReportFilter) -> Vec<ReportRow> {
    let mut out: Vec<ReportRow> = Vec::new();
    let mut from = ReportFrom::Start;
    loop {
        let p = page(t, s, f, from, 50);
        let Some(last) = p.rows.last().map(|r| r.seq) else {
            return out;
        };
        out.extend(p.rows);
        from = ReportFrom::After { seq: last };
    }
}

/// Identifiants des deux catalogues.
fn catalog_ids() -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for lang in ["fr", "en"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../locales")
            .join(lang)
            .join("engine.ftl");
        let text = std::fs::read_to_string(path).expect("catalogue");
        ids.extend(text.lines().filter_map(|l| {
            let (id, _) = l.split_once(" =")?;
            (id.starts_with(|c: char| c.is_ascii_lowercase())
                && id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
            .then(|| id.to_owned())
        }));
    }
    ids
}

/// Ouvre `name`, en fait toutes les analyses, et vérifie les six colonnes de chaque message ;
/// rend leur nombre.
fn check_six_columns(name: &str) -> usize {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, name);
    analyse(
        &t,
        s,
        &[
            AnalysisKind::Tr101290,
            AnalysisKind::Bitrate,
            AnalysisKind::Syntax,
        ],
    );
    let store = std::sync::Arc::clone(t.test_media(s).expect("média").store());
    let catalog = catalog_ids();
    let p = page(&t, s, &ReportFilter::default(), ReportFrom::Start, MAX_PAGE);
    let rows = all_rows(&t, s, &ReportFilter::default());
    assert_eq!(p.total, u64::try_from(rows.len()).unwrap(), "{name}");
    assert_eq!(p.first_row, Some(0));
    // Indexation, timing, et les trois demandées.
    assert!(p.runs.contains(&0) && p.runs.len() == 5, "{:?}", p.runs);
    for row in &rows {
        assert!(!row.sub_family.is_empty(), "{row:?}");
        // Indicateur : celui d'une occurrence TR 101 290, jamais pour une autre famille ; la
        // sous-famille TR est la priorité, première décimale du code.
        let tr = row.family == FamilyName::Tr101290;
        assert_eq!(
            row.indicator.is_some(),
            tr && row.severity != Severity::Info,
            "{row:?}"
        );
        if let Some(code) = row.indicator {
            assert_eq!(row.sub_family, format!("p{}", &code.code()[..1]), "{row:?}");
            assert_eq!(row.tr_priority, Some(code.priority()), "{row:?}");
            let p = serde_json::to_value(code.priority()).unwrap();
            assert_eq!(p.as_str(), Some(row.sub_family.as_str()), "{row:?}");
        } else {
            assert_eq!(row.tr_priority, None, "{row:?}");
        }
        if row.description.id.starts_with("tr-cc-") {
            assert_eq!(row.indicator, Some(TrIndicatorCode::Continuity), "{row:?}");
        }
        assert!(catalog.contains(&row.description.id), "{row:?}");
        let stored = store.message(row.seq).expect("lecture").expect("message");
        assert_eq!(row.offset, stored.offset);
        if row.frame.is_none() && row.offset.is_none() {
            assert!(
                stored.offset.is_none() && stored.decode_idx.is_none(),
                "{row:?}"
            );
        }
        if stored.decode_idx.is_some() {
            assert_eq!(
                row.frame.map(|f| f.decode_idx),
                stored.decode_idx,
                "{row:?}"
            );
        }
    }
    rows.len()
}

#[test]
#[ma_trace::covers("RPT.TABLE.01")]
fn every_message_of_the_reference_ts_has_its_six_columns() {
    // Nombre relevé pour la Tâche 22 (D11 : RPT.TABLE.01 cite « 12 messages »).
    eprintln!("ts_ref : {} messages", check_six_columns("ts_ref"));
    // `ts_ref` peut n'en avoir aucun : la vérification porte aussi sur un fichier qui en a.
    let n = check_six_columns("tr_cc");
    assert!(n > 0, "tr_cc sans message");
    // `tr_sync` a des messages sans PID (perte de synchronisation).
    let n = check_six_columns("tr_sync");
    assert!(n > 0, "tr_sync sans message");
}

/// Un message du moteur n'est qu'un identifiant de catalogue et des paramètres : l'identifiant
/// est une clé des deux catalogues, aucun paramètre n'est une phrase (`Text` : un nom normatif, une référence
/// ou un chemin), sur tous les messages de fichiers qui en produisent de chaque famille.
#[test]
#[ma_trace::covers("I18N.KEYS.01")]
fn engine_messages_carry_only_ids_and_params() {
    let catalog = catalog_ids();
    let mut total = 0;
    for name in [
        "ts_ref",
        "tr_cc",
        "tr_sync",
        "tr_psi",
        "tr_pid",
        "tr_tei",
        "tr_crc",
        "tr_pcr",
        "syn_ts_sps_reserved",
        "syn_sps_reserved",
        "syn_nal_truncated",
    ] {
        let t = engine_with_ffmpeg();
        let s = open_indexed(&t, name);
        // Un flux élémentaire n'a ni couche transport ni débit : seulement la syntaxe.
        let kinds: &[AnalysisKind] = if name.starts_with("syn_") && !name.contains("_ts_") {
            &[AnalysisKind::Syntax]
        } else {
            &[
                AnalysisKind::Tr101290,
                AnalysisKind::Bitrate,
                AnalysisKind::Syntax,
            ]
        };
        analyse(&t, s, kinds);
        for row in all_rows(&t, s, &ReportFilter::default()) {
            let d = &row.description;
            assert!(
                d.id.starts_with(|c: char| c.is_ascii_lowercase())
                    && d.id
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{name} : « {} » n'est pas un identifiant de message",
                d.id
            );
            assert!(catalog.contains(&d.id), "{name} : {} hors catalogue", d.id);
            for (key, value) in &d.params {
                assert!(
                    key.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                    "{name} : {} : nom de paramètre « {key} »",
                    d.id
                );
                if let ParamValue::Text(text) = value {
                    // Une phrase a au moins deux mots de langue naturelle ; une référence
                    // normative (« H.264 §7.4.2.1.1 ») ou un chemin n'en a pas.
                    let words = text
                        .split_whitespace()
                        .filter(|w| w.len() >= 3 && w.chars().all(|c| c.is_ascii_lowercase()))
                        .count();
                    assert!(
                        words < 2,
                        "{name} : {} : le paramètre {key} ressemble à une phrase : « {text} »",
                        d.id
                    );
                }
            }
            total += 1;
        }
    }
    assert!(total > 20, "trop peu de messages vérifiés : {total}");
}

#[test]
fn row_access_matches_sequential_paging() {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "tr_cc");
    analyse(&t, s, &[AnalysisKind::Tr101290, AnalysisKind::Bitrate]);
    let filter = ReportFilter::default();
    let all = all_rows(&t, s, &filter);
    let total = page(&t, s, &filter, ReportFrom::Start, 0).total;
    assert_eq!(total, u64::try_from(all.len()).unwrap());
    assert!(all.len() >= 6, "{}", all.len());
    // 20 rangs répartis sur toutes les lignes.
    for i in 0..20u64 {
        let row = i * (total - 1) / 19;
        let at = page(&t, s, &filter, ReportFrom::Row { row }, 3);
        assert_eq!(at.first_row, Some(row));
        let k = usize::try_from(row).unwrap();
        assert_eq!(at.rows[0], all[k], "rang {row}");
        assert_eq!(at.rows.len(), 3.min(all.len() - k));
    }
    // Au-delà de la dernière ligne : page vide.
    let beyond = page(&t, s, &filter, ReportFrom::Row { row: total }, 3);
    assert!(beyond.rows.is_empty(), "{beyond:?}");
    // Curseurs de fin.
    let last = page(&t, s, &filter, ReportFrom::End, 2);
    assert_eq!(last.rows, all[all.len() - 2..].to_vec());
    let before = page(&t, s, &filter, ReportFrom::Before { seq: all[5].seq }, 2);
    assert_eq!(before.rows, all[3..5].to_vec());
    assert_eq!(before.first_row, None);
}

#[test]
fn filter_without_pid_and_by_pid() {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "tr_sync");
    analyse(&t, s, &[AnalysisKind::Tr101290]);
    let all = all_rows(&t, s, &ReportFilter::default());
    let none = ReportFilter {
        pids: vec![PidFilter::None],
        ..ReportFilter::default()
    };
    let without = all_rows(&t, s, &none);
    assert!(!without.is_empty(), "aucun message sans PID");
    assert!(without.iter().all(|r| r.pid.is_none()), "{without:?}");
    assert_eq!(
        without.len(),
        all.iter().filter(|r| r.pid.is_none()).count()
    );
    let pid = all.iter().find_map(|r| r.pid).expect("message d'un PID");
    let by_pid = ReportFilter {
        pids: vec![PidFilter::Pid { pid }],
        ..ReportFilter::default()
    };
    let on_pid = all_rows(&t, s, &by_pid);
    assert_eq!(
        on_pid.len(),
        all.iter().filter(|r| r.pid == Some(pid)).count()
    );
    let both = ReportFilter {
        pids: vec![PidFilter::None, PidFilter::Pid { pid }],
        ..ReportFilter::default()
    };
    assert_eq!(
        page(&t, s, &both, ReportFrom::Start, 0).total,
        u64::try_from(without.len() + on_pid.len()).unwrap()
    );
}

#[test]
fn counts_and_groups_follow_the_current_analyses() {
    let t = engine_with_ffmpeg();
    // Le lancement automatique du contrôle vidéo ajouterait une analyse, selon l'instant.
    analyses_on_demand(&t);
    let s = open_indexed(&t, "tr_cc");
    let cc = continuity();
    let expected = u64::try_from(
        manifest("tr_cc")
            .expect()
            .iter()
            .filter(|e| e.ind == "1.4")
            .count(),
    )
    .unwrap();
    assert!(expected > 0);
    analyse(&t, s, &[AnalysisKind::Tr101290]);
    let first = counts(&t, s, &ReportFilter::default());
    let on_cc = counts(&t, s, &cc);
    assert_eq!(
        on_cc.errors + on_cc.warnings + on_cc.infos + on_cc.muted,
        expected,
        "{on_cc:?}"
    );
    // Relance : les compteurs et les groupes ne comptent que la nouvelle analyse.
    analyse(&t, s, &[AnalysisKind::Tr101290]);
    let again = counts(&t, s, &ReportFilter::default());
    let totals = |c: &ReportCounts| (c.errors, c.warnings, c.infos, c.muted);
    assert_eq!(totals(&again), totals(&first));
    // `runs` nomme l'analyse comptée : la relance en est une nouvelle.
    assert_ne!(again.runs, first.runs);
    assert_eq!(again.runs.len(), first.runs.len());
    let on_cc = counts(&t, s, &cc);
    assert_eq!(
        on_cc.errors + on_cc.warnings + on_cc.infos + on_cc.muted,
        expected,
        "{on_cc:?}"
    );
    let cc_groups = groups(&t, s, &cc);
    assert!(!cc_groups.is_empty(), "aucun groupe");
    assert!(
        cc_groups
            .iter()
            .all(|g| g.family == FamilyName::Tr101290 && g.first_seq.is_some()),
        "{cc_groups:?}"
    );
    assert_eq!(
        cc_groups.iter().map(|g| g.total).sum::<u64>(),
        expected,
        "{cc_groups:?}"
    );
    // Les lignes viennent toutes de l'analyse courante (ou de l'indexation).
    let rows = page(&t, s, &ReportFilter::default(), ReportFrom::Start, MAX_PAGE);
    assert!(
        rows.rows.iter().all(|r| rows.runs.contains(&r.run)),
        "{:?}",
        rows.runs
    );
}

/// Messages des occurrences de l'indicateur 1.4 (sous-famille : la priorité, « p1 »).
fn continuity() -> ReportFilter {
    ReportFilter {
        families: vec![FamilyName::Tr101290],
        sub_families: vec!["p1".to_owned()],
        ids: vec!["tr-cc-error".to_owned(), "tr-cc-duplicate".to_owned()],
        ..ReportFilter::default()
    }
}

fn set_language(t: &Engine, language: Language) {
    let mut st = t.settings();
    st.ui.language = language;
    t.set_settings(st).expect("réglages");
}

fn search(t: &Engine, s: SessionId, text: &str) -> Vec<ReportRow> {
    all_rows(
        t,
        s,
        &ReportFilter {
            text: Some(text.to_owned()),
            ..ReportFilter::default()
        },
    )
}

#[test]
fn search_follows_the_language() {
    let t = engine_with_ffmpeg();
    set_language(&t, Language::Fr);
    let s = open_indexed(&t, "tr_cc");
    let fr = search(&t, s, "continuité");
    assert!(!fr.is_empty(), "rien trouvé en français");
    assert!(fr.iter().all(|r| r.description.id == "ts-cc-gap"), "{fr:?}");
    let none = search(&t, s, "continuity");
    assert!(none.is_empty(), "{none:?}");
    set_language(&t, Language::En);
    let rebuild = t
        .jobs(s)
        .expect("tâches")
        .value
        .jobs
        .into_iter()
        .find(|j| j.kind == JobKind::SearchRebuild)
        .expect("reconstruction de la recherche lancée");
    let deadline = Instant::now() + WAIT;
    while t
        .jobs(s)
        .expect("tâches")
        .value
        .jobs
        .iter()
        .any(|j| j.job == rebuild.job && j.state != JobState::Done)
    {
        assert!(Instant::now() < deadline, "reconstruction non finie");
        std::thread::sleep(Duration::from_millis(5));
    }
    let en = search(&t, s, "continuity");
    assert_eq!(
        en.iter().map(|r| r.seq).collect::<Vec<_>>(),
        fr.iter().map(|r| r.seq).collect::<Vec<_>>()
    );
    let none = search(&t, s, "continuité");
    assert!(none.is_empty(), "{none:?}");
    // Même langue : rien n'est relancé.
    set_language(&t, Language::En);
    let rebuilds = t
        .jobs(s)
        .expect("tâches")
        .value
        .jobs
        .iter()
        .filter(|j| j.kind == JobKind::SearchRebuild)
        .count();
    assert_eq!(rebuilds, 1);
}

/// Tâches `SearchRebuild` de `s` : (toutes, non finies).
fn rebuilds(t: &Engine, s: SessionId) -> (usize, usize) {
    let jobs = t.jobs(s).expect("tâches").value.jobs;
    let all: Vec<_> = jobs
        .iter()
        .filter(|j| j.kind == JobKind::SearchRebuild)
        .collect();
    let live = all
        .iter()
        .filter(|j| matches!(j.state, JobState::Pending | JobState::Running))
        .count();
    (all.len(), live)
}

/// Drapeau `PF_EXITING` du noyau (champ `flags` de `/proc/<tid>/stat`) : le fil est dans
/// `do_exit`, il n'exécute plus de code de l'application.
const PF_EXITING: u64 = 0x4;

/// Fils `ma-search` du processus (un processus par test sous nextest), hors fils en sortie : un
/// fil joint reste listé un instant dans `/proc` (le noyau réveille la jonction au début de
/// `do_exit`, avant de le retirer), avec `PF_EXITING` ; sous charge, l'instant dure assez pour
/// que le fil suivant soit déjà lancé.
fn search_threads() -> usize {
    std::fs::read_dir("/proc/self/task").map_or(0, |d| {
        d.filter_map(Result::ok)
            .filter(|e| {
                std::fs::read_to_string(e.path().join("comm"))
                    .is_ok_and(|c| c.trim() == "ma-search")
            })
            .filter(|e| {
                // Après le nom (entre parenthèses) : état, ppid, pgrp, session, tty, tpgid, flags.
                let stat = std::fs::read_to_string(e.path().join("stat")).unwrap_or_default();
                let flags = stat
                    .rsplit_once(')')
                    .and_then(|(_, rest)| rest.split_whitespace().nth(6))
                    .and_then(|f| f.parse::<u64>().ok());
                flags.is_some_and(|f| f & PF_EXITING == 0)
            })
            .count()
    })
}

/// Attend qu'aucune reconstruction ne reste en vie ; rend le plus grand nombre de fils
/// `ma-search` et de tâches en vie vus ensemble.
fn settle_rebuilds(t: &Engine, s: SessionId) -> (usize, usize) {
    let deadline = Instant::now() + WAIT;
    let (mut threads, mut live) = (0, 0);
    loop {
        threads = threads.max(search_threads());
        let now = rebuilds(t, s).1;
        live = live.max(now);
        if now == 0 && search_threads() == 0 {
            return (threads, live);
        }
        assert!(Instant::now() < deadline, "reconstructions non finies");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn rapid_language_changes_end_in_the_last_language() {
    let t = engine_with_ffmpeg();
    set_language(&t, Language::Fr);
    let s = open_indexed(&t, "tr_cc");
    let fr = search(&t, s, "continuité");
    assert!(!fr.is_empty(), "rien trouvé en français");
    // Relevé après chaque changement, pendant la rafale, puis jusqu'au repos.
    let (mut threads, mut live) = (0, 0);
    for language in [Language::En, Language::Fr]
        .into_iter()
        .cycle()
        .take(20)
        .chain([Language::En])
    {
        set_language(&t, language);
        threads = threads.max(search_threads());
        live = live.max(rebuilds(&t, s).1);
    }
    assert!(threads <= 1, "{threads} fils ma-search ensemble (rafale)");
    assert!(live <= 1, "{live} reconstructions en vie ensemble (rafale)");
    let (threads, live) = settle_rebuilds(&t, s);
    assert!(threads <= 1, "{threads} fils ma-search ensemble");
    assert!(live <= 1, "{live} reconstructions en vie ensemble");
    let en = search(&t, s, "continuity");
    assert_eq!(
        en.iter().map(|r| r.seq).collect::<Vec<_>>(),
        fr.iter().map(|r| r.seq).collect::<Vec<_>>(),
        "dernière langue demandée : anglais"
    );
    assert!(
        search(&t, s, "continuité").is_empty(),
        "index encore en français"
    );
}

#[test]
fn cancelled_pending_rebuild_is_retried_by_the_next_change() {
    let t = engine_with_ffmpeg();
    set_language(&t, Language::Fr);
    let s = open_indexed(&t, "tr_cc");
    // Les deux fils `ma-bg` occupés : la reconstruction reste en attente.
    let (release_a, until_a) = std::sync::mpsc::channel::<()>();
    let (release_b, until_b) = std::sync::mpsc::channel::<()>();
    t.test_occupy_background(until_a);
    t.test_occupy_background(until_b);
    set_language(&t, Language::En);
    let job = t
        .jobs(s)
        .expect("tâches")
        .value
        .jobs
        .into_iter()
        .find(|j| j.kind == JobKind::SearchRebuild)
        .expect("reconstruction lancée");
    assert_eq!(job.state, JobState::Pending);
    t.cancel_job(s, job.job).expect("annulation");
    assert_eq!(wait_job(&t.rx, job.job, WAIT).state, JobState::Cancelled);
    drop((release_a, release_b));
    assert_eq!(settle_rebuilds(&t, s).1, 0);
    assert!(
        search(&t, s, "continuity").is_empty(),
        "jamais reconstruite"
    );
    // La même langue, redemandée, relance.
    set_language(&t, Language::En);
    assert_eq!(rebuilds(&t, s).0, 2, "reconstruction relancée");
    settle_rebuilds(&t, s);
    assert!(
        !search(&t, s, "continuity").is_empty(),
        "index pas en anglais"
    );
    assert!(
        search(&t, s, "continuité").is_empty(),
        "index encore en français"
    );
}

#[test]
fn orphan_rebuild_then_language_back_ends_in_the_settings_language() {
    // Reconstructions tenues avant leur début jusqu'à `go`.
    let gate = Arc::new((Mutex::new((0_u32, false)), Condvar::new()));
    let hook = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        search_rebuild: Some(Arc::new(move || {
            let (lock, cv) = &*hook;
            let mut held = lock.lock().unwrap();
            held.0 += 1;
            cv.notify_all();
            while !held.1 {
                held = cv.wait(held).unwrap();
            }
            None
        })),
        ..TestHooks::default()
    });
    set_language(&t, Language::Fr);
    let s = open_indexed(&t, "tr_cc");
    set_language(&t, Language::En);
    // Reconstruction vers l'anglais en cours (fil `ma-search` tenu), puis sa tâche annulée.
    {
        let (lock, cv) = &*gate;
        let held = lock.lock().unwrap();
        let (held, timeout) = cv.wait_timeout_while(held, WAIT, |h| h.0 == 0).unwrap();
        assert!(!timeout.timed_out(), "reconstruction jamais commencée");
        drop(held);
    }
    let job = t
        .jobs(s)
        .expect("tâches")
        .value
        .jobs
        .into_iter()
        .find(|j| j.kind == JobKind::SearchRebuild)
        .expect("reconstruction lancée");
    assert_eq!(job.state, JobState::Running);
    t.cancel_job(s, job.job).expect("annulation");
    assert_eq!(wait_job(&t.rx, job.job, WAIT).state, JobState::Cancelled);
    // L'orphelin réussit : l'index passe à l'anglais, langue des réglages.
    {
        let (lock, cv) = &*gate;
        lock.lock().unwrap().1 = true;
        cv.notify_all();
    }
    settle_rebuilds(&t, s);
    assert!(
        !search(&t, s, "continuity").is_empty(),
        "orphelin non appliqué"
    );
    // Retour au français : reconstruit.
    set_language(&t, Language::Fr);
    settle_rebuilds(&t, s);
    assert!(
        !search(&t, s, "continuité").is_empty(),
        "index pas en français"
    );
    assert!(
        search(&t, s, "continuity").is_empty(),
        "index encore en anglais"
    );
}

#[test]
fn search_rebuild_failure_carries_its_cause() {
    // Première reconstruction tenue jusqu'à `go`, puis en échec d'entrée-sortie ; les suivantes
    // passent. Sa tâche annulée pendant l'attente : l'échec de l'orphelin va au journal, avec sa
    // cause.
    let gate = Arc::new((Mutex::new((0_u32, false)), Condvar::new()));
    let hook = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        search_rebuild: Some(Arc::new(move || {
            let (lock, cv) = &*hook;
            let mut held = lock.lock().unwrap();
            held.0 += 1;
            if held.0 > 1 {
                return None;
            }
            cv.notify_all();
            while !held.1 {
                held = cv.wait(held).unwrap();
            }
            Some(ma_store::StoreError::Io(std::io::ErrorKind::Other.into()))
        })),
        ..TestHooks::default()
    });
    set_language(&t, Language::Fr);
    let s = open_indexed(&t, "tr_cc");
    set_language(&t, Language::En);
    {
        let (lock, cv) = &*gate;
        let held = lock.lock().unwrap();
        let (held, timeout) = cv.wait_timeout_while(held, WAIT, |h| h.0 == 0).unwrap();
        assert!(!timeout.timed_out(), "reconstruction jamais commencée");
        drop(held);
    }
    let job = t
        .jobs(s)
        .expect("tâches")
        .value
        .jobs
        .into_iter()
        .find(|j| j.kind == JobKind::SearchRebuild)
        .expect("reconstruction lancée");
    t.cancel_job(s, job.job).expect("annulation");
    assert_eq!(wait_job(&t.rx, job.job, WAIT).state, JobState::Cancelled);
    {
        let (lock, cv) = &*gate;
        lock.lock().unwrap().1 = true;
        cv.notify_all();
    }
    settle_rebuilds(&t, s);
    let failed: Vec<_> = t
        .lifecycle()
        .messages
        .into_iter()
        .filter(|m| m.message.id == "lifecycle-search-rebuild-failed")
        .map(|m| m.message.params)
        .collect();
    assert_eq!(
        failed,
        vec![vec![(
            "cause".to_owned(),
            ma_engine::api::ParamValue::Text("io".to_owned())
        )]]
    );
}

#[test]
fn report_counts_follow_the_indexing() {
    let t = engine_with_ffmpeg();
    let s = t.open(&corpus_file("tr_cc"), None);
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    let mut complete = false;
    // Jusqu'à la fin de l'indexation, puis le temps que l'intervalle de fusion rende la
    // dernière valeur.
    loop {
        let left = if complete {
            Duration::from_millis(500)
        } else {
            deadline.saturating_duration_since(Instant::now())
        };
        match t.rx.recv_timeout(left) {
            Some(Event::ReportCounts { session, counts }) if session == s => seen.push(counts),
            Some(Event::IndexProgress { session, index, .. }) if session == s && index.complete => {
                complete = true;
            }
            Some(_) => {}
            None if complete => break,
            None => panic!("indexation non finie"),
        }
    }
    // Aucune analyse lancée : les compteurs sont ceux des messages de l'indexation.
    let now = counts(&t, s, &ReportFilter::default());
    assert!(now.warnings > 0, "{now:?}");
    assert_eq!(seen.last(), Some(&now), "{seen:?}");
}

#[test]
fn report_target_of_the_first_continuity_error() {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "tr_cc");
    analyse(&t, s, &[AnalysisKind::Tr101290]);
    let first = manifest("tr_cc")
        .expect()
        .iter()
        .filter(|e| e.ind == "1.4")
        .map(|e| e.packet)
        .min()
        .expect("1.4 au manifeste");
    let cc = continuity();
    let row = page(&t, s, &cc, ReportFrom::Start, 1)
        .rows
        .into_iter()
        .next()
        .expect("1re erreur 1.4");
    assert_eq!(row.packet, Some(first));
    // Image attendue : la dernière image de la vidéo par défaut qui commence au plus au
    // paquet de l'erreur.
    let media = t.test_media(s).expect("média");
    let video = media.videos()[0].id;
    let published = media.source(video).expect("source").len();
    let offset = first * 188;
    let expected = (0..published)
        .take_while(|&k| {
            media
                .frame_info(video, k)
                .expect("détail")
                .expect("image")
                .offset
                <= offset
        })
        .last()
        .expect("image avant l'erreur");
    let got = target(&t, s, row.seq).expect("image du message");
    assert_eq!((got.video, got.decode_idx), (video, expected));
    assert_eq!(row.frame, Some(got));
    assert!(got.pres_idx.is_some());
    // Message inconnu : aucune image.
    assert_eq!(target(&t, s, u64::MAX >> 12), None);
}

#[test]
fn report_of_frame_lists_its_messages() {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "syn_ts_sps_reserved");
    analyse(&t, s, &[AnalysisKind::Syntax]);
    let video = t.session().file.and_then(|f| f.video).expect("piste");
    let rows = value(
        &t,
        s,
        t.report_of_frame(s, video, 0, MAX_PAGE),
        JobResult::into_report_of_frame,
    );
    assert!(!rows.more, "tous les messages de l'image");
    assert_eq!((rows.video, rows.decode_idx), (video, 0), "image rappelée");
    let row = rows
        .rows
        .iter()
        .find(|r| r.description.id == "syn-h264-sps-reserved-zero")
        .unwrap_or_else(|| panic!("{rows:?}"));
    assert_eq!(row.family, FamilyName::Syntax);
    assert_eq!(row.frame.map(|f| (f.video, f.decode_idx)), Some((video, 0)));
    // Plafond atteint : `more` dit que d'autres messages de l'image suivent.
    let n = u32::try_from(rows.rows.len()).unwrap();
    let cut = value(
        &t,
        s,
        t.report_of_frame(s, video, 0, n - 1),
        JobResult::into_report_of_frame,
    );
    assert!(cut.more);
    assert_eq!(cut.rows[..], rows.rows[..rows.rows.len() - 1]);
    assert_eq!(
        t.report_of_frame(s, video + 1, 0, 10),
        Err(ApiError::UnknownVideo { video: video + 1 })
    );
}

/// UI.SYNC.01 : `report_of_frame` rend exactement les messages dont l'image (colonne « Image »,
/// `report_target`) est l'image demandée, y compris ceux du transport situés par leur seule
/// position et ceux d'un autre PID du programme (`tr_cc` : erreurs de continuité sur l'audio).
#[test]
fn report_of_frame_is_the_inverse_of_the_frame_column() {
    for name in ["tr_cc", "mpts_3prog"] {
        let t = engine_with_ffmpeg();
        let s = open_indexed(&t, name);
        analyse(&t, s, &[AnalysisKind::Tr101290]);
        let rows = all_rows(&t, s, &ReportFilter::default());
        let mut frames: BTreeSet<(u32, u32)> = BTreeSet::new();
        for r in &rows {
            if let Some(f) = r.frame {
                frames.insert((f.video, f.decode_idx));
            }
        }
        assert!(
            rows.iter().any(|r| r.frame.is_some() && r.pid != Some(256)),
            "{name} : un message situé hors du PID de la vidéo"
        );
        for (video, decode_idx) in frames {
            let of = value(
                &t,
                s,
                t.report_of_frame(s, video, decode_idx, MAX_PAGE),
                JobResult::into_report_of_frame,
            );
            assert!(!of.more);
            let got: Vec<u64> = of.rows.iter().map(|r| r.seq).collect();
            let want: Vec<u64> = rows
                .iter()
                .filter(|r| {
                    r.frame
                        .is_some_and(|f| (f.video, f.decode_idx) == (video, decode_idx))
                })
                .map(|r| r.seq)
                .collect();
            assert_eq!(got, want, "{name}, image {decode_idx} de {video}");
        }
    }
}

#[test]
fn page_limit_is_enforced() {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "ts_ref");
    let invalid = ApiError::InvalidRequest {
        field: RequestField::Limit,
    };
    assert_eq!(
        t.report_page(s, ReportFilter::default(), ReportFrom::Start, MAX_PAGE + 1),
        Err(invalid.clone())
    );
    assert_eq!(t.report_of_frame(s, 0, 0, MAX_PAGE + 1), Err(invalid));
    assert!(
        t.report_page(s, ReportFilter::default(), ReportFrom::Start, MAX_PAGE)
            .is_ok()
    );
}

/// Chaînes du JSON, avec la clé qui les porte.
fn strings(v: &serde_json::Value, key: &str, out: &mut Vec<(String, String)>) {
    match v {
        serde_json::Value::String(s) => out.push((key.to_owned(), s.clone())),
        serde_json::Value::Array(a) => a.iter().for_each(|x| strings(x, key, out)),
        serde_json::Value::Object(o) => o.iter().for_each(|(k, x)| strings(x, k, out)),
        _ => {}
    }
}

#[test]
fn rows_have_no_text() {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "tr_cc");
    analyse(&t, s, &[AnalysisKind::Tr101290]);
    let p = page(&t, s, &ReportFilter::default(), ReportFrom::Start, MAX_PAGE);
    assert!(!p.rows.is_empty(), "rapport vide");
    let mut found = Vec::new();
    strings(&serde_json::to_value(&p).expect("JSON"), "", &mut found);
    strings(
        &serde_json::to_value(groups(&t, s, &ReportFilter::default())).expect("JSON"),
        "",
        &mut found,
    );
    for (key, text) in found {
        // Seules les valeurs `Text` des paramètres (noms normatifs, chemins) peuvent en porter.
        assert!(
            !text.contains(' ') || key == "value",
            "texte dans la réponse : {key} = {text:?}"
        );
    }
}

#[test]
fn report_replies_name_their_session() {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "ts_ref");
    assert!(matches!(
        t.report_page(s, ReportFilter::default(), ReportFrom::Start, 10),
        Ok(Reply::Ready { session, .. }) if session == s
    ));
    // La voie « requêtes » occupée : la requête dépasse son budget. Poignée de main :
    // `lane_reads` n'avance qu'une fois le verrou de la voie pris.
    let store = std::sync::Arc::clone(t.test_media(s).expect("média").store());
    let reads = store.lane_reads(ReadLane::Query);
    let holder = std::sync::Arc::clone(&store);
    let busy = std::thread::spawn(move || holder.sleep_on(ReadLane::Query, 400));
    let deadline = Instant::now() + WAIT;
    while store.lane_reads(ReadLane::Query) == reads {
        assert!(Instant::now() < deadline, "voie jamais prise");
        std::thread::yield_now();
    }
    let reply = t
        .report_page(s, ReportFilter::default(), ReportFrom::Start, 10)
        .expect("page");
    let Reply::Deferred { session, job } = reply else {
        panic!("réponse non différée : {reply:?}");
    };
    assert_eq!(session, s);
    busy.join().expect("fil").expect("attente sur la voie");
    let deadline = Instant::now() + WAIT;
    let answer = loop {
        match t.job_result(s, job) {
            Err(ApiError::NotReady { .. }) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            other => break other.expect("résultat différé"),
        }
    };
    assert_eq!(answer.session, s);
    assert!(matches!(answer.value, JobResult::ReportPage { .. }));
    // Session fermée : `SessionClosed`, pour chaque requête du rapport.
    t.close(s).expect("fermeture");
    let closed = ApiError::SessionClosed { session: s };
    assert_eq!(
        t.report_counts(s, ReportFilter::default()),
        Err(closed.clone())
    );
    assert_eq!(
        t.report_groups(s, ReportFilter::default()),
        Err(closed.clone())
    );
    assert_eq!(t.report_target(s, 0), Err(closed.clone()));
    assert_eq!(t.report_of_frame(s, 0, 0, 1), Err(closed));
}

/// `ts_ref` sans l'avant-dernier paquet de la vidéo (PID 0x100) : rupture de continuité au
/// dernier paquet, situé après le début de la dernière image.
fn ts_ref_with_a_tail_gap(dir: &Path) -> std::path::PathBuf {
    let data = std::fs::read(corpus_file("ts_ref")).expect("ts_ref");
    let pid = |p: &[u8]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    let video: Vec<usize> = data
        .as_chunks::<188>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, p)| pid(*p) == 0x100)
        .map(|(i, _)| i)
        .collect();
    let gone = video[video.len() - 2];
    let mut out = data[..gone * 188].to_vec();
    out.extend_from_slice(&data[(gone + 1) * 188..]);
    let path = dir.join("ts_ref_tail_gap.ts");
    std::fs::write(&path, out).expect("écriture");
    path
}

/// Index complet : un message situé par sa seule position après le début de la dernière image
/// est dans cette image, comme les points de débit et les occurrences TR 101 290 (même règle).
#[test]
fn report_message_after_the_last_frame_start_is_in_the_last_frame() {
    let dir = tempfile::tempdir().expect("dossier");
    let path = ts_ref_with_a_tail_gap(dir.path());
    let t = engine_with_ffmpeg();
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    let media = t.test_media(s).expect("média");
    assert!(media.progress().complete);
    let video = media.videos()[0].id;
    let last = media.source(video).expect("source").len() - 1;
    let start = media
        .frame_info(video, last)
        .expect("détail")
        .expect("dernière image")
        .offset;
    let tail: Vec<ReportRow> = all_rows(&t, s, &ReportFilter::default())
        .into_iter()
        .filter(|r| r.offset.is_some_and(|o| o > start))
        .collect();
    assert!(!tail.is_empty(), "aucun message après la dernière image");
    for row in &tail {
        let frame = row.frame.expect("image du message");
        assert_eq!((frame.video, frame.decode_idx), (video, last), "{row:?}");
        assert_eq!(target(&t, s, row.seq), Some(frame), "{row:?}");
    }
}

/// `ts_two_videos` sans un paquet de la piste audio, un de la 1re vidéo et un de la 2e.
fn two_videos_with_gaps(dir: &Path) -> std::path::PathBuf {
    let data = std::fs::read(corpus_file("ts_two_videos")).expect("ts_two_videos");
    let packets = data.as_chunks::<188>().0;
    let pid = |p: &[u8; 188]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    let middle = |of: u16| {
        let at = packets.iter().enumerate().filter(|(_, p)| pid(p) == of);
        // Milieu d'un PES : ni début d'image, ni point d'accès.
        let at: Vec<_> = at
            .filter(|(_, p)| p[1] & 0x40 == 0)
            .map(|(i, _)| i)
            .collect();
        at[at.len() / 2]
    };
    let gone = [0x100, 0x101, 0x110].map(middle);
    let kept = packets.iter().enumerate();
    let out: Vec<u8> = kept
        .filter(|(i, _)| !gone.contains(i))
        .flat_map(|(_, p)| *p)
        .collect();
    let path = dir.join("two_videos_gaps.ts");
    std::fs::write(&path, out).expect("écriture");
    path
}

/// Images des lignes, par `seq`.
fn frames_of(rows: &[ReportRow]) -> BTreeMap<u64, Option<(u32, u32)>> {
    rows.iter()
        .map(|r| (r.seq, r.frame.map(|f| (f.video, f.decode_idx))))
        .collect()
}

/// La vidéo choisie situe les messages de son programme qui ne sont à aucune vidéo ; ceux d'une
/// vidéo restent sur elle (ceux de la vidéo choisie y viennent, s'ils n'ont qu'une position), et
/// `report_of_frame` suit la même règle.
#[covers("RPT.VIDEO.01")]
#[test]
fn selected_video_locates_messages() {
    let dir = tempfile::tempdir().expect("dossier");
    let path = two_videos_with_gaps(dir.path());
    let t = engine_with_ffmpeg();
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    analyse(&t, s, &[AnalysisKind::Tr101290, AnalysisKind::Syntax]);
    let before = all_rows(&t, s, &ReportFilter::default());
    let media = t.test_media(s).expect("média");
    t.select_video(s, 0x110).expect("vidéo choisie");
    let after = all_rows(&t, s, &ReportFilter::default());
    let (old, new) = (frames_of(&before), frames_of(&after));
    let start = |i: u32| {
        let info = media.frame_info(0x110, i).expect("détail");
        info.map(|f| f.offset)
    };
    let (mut moved, mut own) = (0, 0);
    for r in &after {
        let own_pid = r.pid.filter(|_| r.family != FamilyName::Tr101290);
        let at_home = old[&r.seq].is_some_and(|f| own_pid.map(u32::from) == Some(f.0));
        if at_home {
            assert_eq!(new[&r.seq], old[&r.seq], "{r:?}");
            own += 1;
            continue;
        }
        let Some((video, _)) = old[&r.seq] else {
            continue;
        };
        assert_eq!(video, 0x100, "vidéo par défaut du programme");
        let (Some(offset), Some((video, i))) = (r.offset, new[&r.seq]) else {
            continue;
        };
        assert_eq!(video, 0x110, "{r:?}");
        assert!(start(i).is_some_and(|o| o <= offset), "{r:?}");
        assert!(start(i + 1).is_none_or(|o| offset < o), "{r:?}");
        assert_eq!(
            target(&t, s, r.seq).map(|f| (f.video, f.decode_idx)),
            Some((0x110, i))
        );
        moved += 1;
    }
    assert!(moved > 0 && own > 0, "{after:#?}");
    let frames: BTreeSet<_> = new.values().flatten().copied().collect();
    for (video, decode_idx) in frames.into_iter().filter(|f| f.0 == 0x110) {
        let of = value(
            &t,
            s,
            t.report_of_frame(s, video, decode_idx, MAX_PAGE),
            JobResult::into_report_of_frame,
        );
        let got: Vec<u64> = of.rows.iter().map(|r| r.seq).collect();
        let want: Vec<u64> = new
            .iter()
            .filter(|(_, f)| **f == Some((video, decode_idx)))
            .map(|(seq, _)| *seq)
            .collect();
        assert_eq!(got, want, "image {decode_idx} de {video}");
    }
    // Un message propre à une vidéo mène à une image de cette vidéo, quelle que soit la vidéo choisie,
    // même quand il n'a que sa position.
    let store = media.store();
    let mut by_position = BTreeSet::new();
    for rows in [&before, &after] {
        for r in rows {
            let own = r.pid.filter(|p| [0x100, 0x110].contains(p));
            let Some(own) = own.filter(|_| r.family != FamilyName::Tr101290) else {
                continue;
            };
            if let Some(f) = r.frame {
                assert_eq!(f.video, u32::from(own), "{r:?}");
                let m = store.message(r.seq).expect("lecture").expect("message");
                if m.decode_idx.is_none() {
                    by_position.insert(own);
                }
            }
        }
    }
    assert_eq!(by_position, BTreeSet::from([0x100, 0x110]));
    t.select_video(s, 0x100).expect("vidéo choisie");
    for (seq, frame) in &old {
        let Some((0x100, decode_idx)) = *frame else {
            continue;
        };
        let r = t.report_of_frame(s, 0x100, decode_idx, MAX_PAGE);
        let of = value(&t, s, r, JobResult::into_report_of_frame);
        assert!(of.rows.iter().any(|r| r.seq == *seq), "{seq}");
        let here = |r: &ReportRow| r.frame.is_some_and(|f| f.video == 0x100);
        assert!(of.rows.iter().all(here), "{of:?}");
    }
    let back = all_rows(&t, s, &ReportFilter::default());
    assert_eq!(frames_of(&back), old);
}

/// Borne de l'espace de travail atteinte pendant l'indexation d'un TS (WORK.MAX.01, M8a
/// Tâche 11) : l'index s'arrête comme sur une annulation (vu `cancelled`, tâche `Cancelled`,
/// jamais en échec ni en erreur interne), ses images publiées restent, et le rapport porte
/// `store-workspace-full`.
#[test]
#[ma_trace::covers("WORK.MAX.01")]
fn workspace_bound_stops_the_index_like_a_cancellation() {
    let config = tempfile::TempDir::new().unwrap();
    let files = tempfile::TempDir::new().unwrap();
    let ws = ma_store::TempWorkspace::new().unwrap();
    let o = common::options(
        config.path(),
        &ws,
        Arc::new(ma_ffmpeg::FfmpegFactory::default()),
        Arc::new(ma_open::FsResolver),
        TestHooks::default(),
    );
    // La base seule dépasse un octet : la borne est vue dès la première image publiée.
    ws.set_max_bytes(Some(1));
    let (engine, rx) = Engine::start(o).unwrap();
    let t = TestEngine {
        engine,
        rx,
        config,
        files,
        workspace: None,
    };
    let s = t.open(&corpus_file("ts_tr"), None);
    let deadline = Instant::now() + WAIT;
    let file = loop {
        while let Some(e) = t.rx.try_recv() {
            assert!(
                !matches!(
                    e,
                    Event::Session {
                        state: SessionState::Failed,
                        ..
                    }
                ),
                "{e:?}"
            );
        }
        let f = t.session().file;
        if let Some(f) = f.filter(|f| f.index.cancelled || f.index.complete) {
            break f;
        }
        assert!(Instant::now() < deadline, "indexation ni arrêtée ni finie");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(file.index.cancelled && !file.index.complete, "{file:?}");
    let published = file.videos.iter().map(|v| v.published).sum::<u32>();
    assert!(published > 0 && published < 500, "{published}");
    let jobs = t.jobs(s).unwrap().value.jobs;
    let index = jobs.iter().find(|j| j.kind == JobKind::Index).unwrap();
    assert_eq!(index.state, JobState::Cancelled, "{index:?}");
    assert_eq!(t.session().state, SessionState::Ready);
    let rows = all_rows(&t, s, &ReportFilter::default());
    assert!(
        rows.iter()
            .any(|r| r.description.id == "store-workspace-full"),
        "{rows:?}"
    );
}
