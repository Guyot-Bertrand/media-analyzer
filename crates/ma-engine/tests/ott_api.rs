//! API OTT du moteur (M8a, Tâche 14) : ouverture d'une URL, variantes, segments, événements,
//! texte des manifestes, alignement des segments entre variantes, reconstitution, annulation,
//! espace de travail, réglages réseau. Serveur HTTP local (`TestServer`), jamais Internet.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{WAIT, engine_with_ffmpeg};
use ma_engine::Engine;
use ma_engine::api::{
    AnalysisKind, ApiError, Event, EventOrder, ExportFormat, FamilyName, JobResult, JobState,
    Locale, ManifestLineKind, ManifestPos, ManifestRef, NetworkSettings, NodeKind, OttSettings,
    PassState, Reply, ReportExport, ReportFilter, ReportFrom, ReportSettings, RunState, SessionId,
    SessionState, Settings, StructureNode,
};
use ma_engine::events::EventReceiver;
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::{Fault, TestServer};

/// Fixture principale : 4 variantes vidéo (1080p, 720p, 360p, 180p) de `ts_ref` en 3 segments ;
/// segment 1 du 180p décalé de 40 ms ; `EXT-X-DISCONTINUITY` avant le segment 2 ;
/// `EXT-X-DATERANGE` avant le segment 1 ; un rendu audio déclaré.
fn main_spec() -> HlsSpec {
    let mut spec = HlsSpec::new("ts_ref", 4, 3);
    for (v, res) in [(1920, 1080), (1280, 720), (640, 360), (320, 180)]
        .into_iter()
        .enumerate()
    {
        spec.variants[v].resolution = Some(res);
    }
    spec.pts_shift = vec![((3, 1), 3600)];
    spec.discontinuities = vec![2];
    spec.tags = vec![(
        1,
        "#EXT-X-DATERANGE:ID=\"ad-1\",START-DATE=\"2026-01-01T00:00:02Z\",DURATION=10".to_owned(),
    )];
    spec.audio_rendition = Some("fr".to_owned());
    spec
}

/// Serveur de la fixture ; playlist du 360p en 404.
fn serve(fx: &HlsFixture) -> TestServer {
    let server = TestServer::start(fx.dir().to_owned());
    server.fault(&fx.media(2), Fault::NotFound);
    server
}

/// Attend `Ready` (ou `Failed`, qui fait échouer le test) de la session `id`.
fn wait_ready(rx: &EventReceiver, id: SessionId) {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e = rx
            .recv_timeout(left)
            .unwrap_or_else(|| panic!("session {id:?} pas prête en {WAIT:?}"));
        if let Event::Session {
            session: Some(s),
            state,
            error,
        } = e
            && s == id
        {
            assert_ne!(state, SessionState::Failed, "échec : {error:?}");
            if state == SessionState::Ready {
                return;
            }
        }
    }
}

/// Valeur d'une réponse, attendue si elle est différée.
fn value<T>(
    engine: &Engine,
    reply: Result<Reply<T>, ApiError>,
    into: fn(JobResult) -> Option<T>,
) -> T {
    match reply.expect("réponse") {
        Reply::Ready { value, .. } => value,
        Reply::Deferred { session, job } => {
            let deadline = Instant::now() + WAIT;
            loop {
                match engine.job_result(session, job) {
                    Ok(a) => return into(a.value).expect("variante du résultat"),
                    Err(ApiError::NotReady { .. }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("résultat différé : {e:?}"),
                }
            }
        }
    }
}

/// Attend la fin de l'indexation de la session courante.
fn wait_index(engine: &Engine) {
    let deadline = Instant::now() + WAIT;
    while !engine.session().file.is_some_and(|f| f.index.complete) {
        assert!(Instant::now() < deadline, "indexation non finie");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// État du contrôle du manifeste (`analyses`).
fn control_state(engine: &Engine, id: SessionId) -> Option<RunState> {
    engine
        .analyses(id)
        .ok()?
        .value
        .analyses
        .into_iter()
        .find(|a| a.kind == AnalysisKind::Manifest)?
        .current
        .map(|c| c.state)
}

/// Attend la fin du contrôle.
fn wait_control(engine: &Engine, id: SessionId) -> RunState {
    let deadline = Instant::now() + WAIT;
    loop {
        match control_state(engine, id) {
            Some(RunState::Running) | None => {}
            Some(s) => return s,
        }
        assert!(Instant::now() < deadline, "contrôle non fini");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn find<'a>(n: &'a StructureNode, id: &str) -> Option<&'a StructureNode> {
    if n.id == id {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, id))
}

/// Fils vivants du processus dont le nom est `name` (Linux).
fn threads_named(name: &str) -> usize {
    std::fs::read_dir("/proc/self/task").map_or(0, |d| {
        d.filter_map(Result::ok)
            .filter(|t| {
                std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.trim_end() == name)
            })
            .count()
    })
}

/// Ouvre la fixture principale par URL et attend la session du manifeste.
fn open_main(t: &common::TestEngine, server: &TestServer, fx: &HlsFixture) -> SessionId {
    let id = t
        .engine
        .open_url(server.url(fx.master()).as_str())
        .expect("open_url");
    wait_ready(&t.rx, id);
    id
}

#[ma_trace::covers("PERF.OTT.OPEN.01")]
#[test]
fn open_url_then_structure_has_variants() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    let start = Instant::now();
    let id = open_main(&t, &server, &fx);
    let s = value(&t, t.structure(id), JobResult::into_structure);
    let elapsed = start.elapsed();
    assert!(elapsed < Duration::from_secs(2), "arbre en {elapsed:?}");
    assert!(matches!(
        s.root.kind,
        NodeKind::Manifest { live: false, .. }
    ));
    for v in 0..4 {
        let n = find(&s.root, &format!("variant:{v}")).expect("nœud de variante");
        let NodeKind::Variant {
            analyzed, error, ..
        } = &n.kind
        else {
            panic!("nature {:?}", n.kind);
        };
        assert!(!analyzed, "aucune variante ouverte d'office (4 vidéos)");
        assert_eq!(error.as_deref() == Some("404"), v == 2, "variante {v}");
    }
    assert!(find(&s.root, "rendition:0").is_some());
}

#[ma_trace::covers("SEG.TABLE.01")]
#[test]
fn analyze_variant_new_session_keeps_control() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let next = t.analyze_variant(id, Some(1)).expect("analyze_variant");
    assert_ne!(next, id);
    wait_ready(&t.rx, next);
    assert!(matches!(
        t.structure(id),
        Err(ApiError::SessionClosed { .. })
    ));
    let s = value(&t, t.structure(next), JobResult::into_structure);
    let v1 = find(&s.root, "variant:1").expect("variante 1");
    assert!(matches!(v1.kind, NodeKind::Variant { analyzed: true, .. }));
    assert!(
        v1.children
            .iter()
            .any(|c| matches!(c.kind, NodeKind::TransportStream { .. })),
        "sous-arbre TS sous la variante analysée"
    );
    // Le contrôle du manifeste continue dans la nouvelle session.
    assert!(control_state(&t, next).is_some());
    assert_ne!(wait_control(&t, next), RunState::Cancelled);
    wait_index(&t);
    // Revue (M3) : les messages HLS du manifeste sont au rapport de la nouvelle session.
    let hls = ReportFilter {
        families: vec![ma_engine::api::FamilyName::Hls],
        ..ReportFilter::default()
    };
    let page = value(
        &t,
        t.report_page(next, hls.clone(), ReportFrom::Start, 10),
        JobResult::into_report_page,
    );
    assert!(page.total > 0, "aucun message HLS dans la nouvelle session");
    // Revue (M5) : ils colorent les nœuds du manifeste, jamais le sous-arbre du TS.
    let hls_counts = value(
        &t,
        t.report_counts(next, hls),
        JobResult::into_report_counts,
    );
    let all = value(
        &t,
        t.report_counts(next, ReportFilter::default()),
        JobResult::into_report_counts,
    );
    assert!(
        hls_counts.errors + hls_counts.warnings > 0,
        "{hls_counts:?}"
    );
    let s = value(&t, t.structure(next), JobResult::into_structure);
    let v1 = find(&s.root, "variant:1").expect("variante 1");
    let ts = v1
        .children
        .iter()
        .find(|c| matches!(c.kind, NodeKind::TransportStream { .. }))
        .expect("sous-arbre TS");
    assert!(
        ts.errors + ts.warnings
            <= (all.errors + all.warnings) - (hls_counts.errors + hls_counts.warnings),
        "TS {}/{} ; tout {all:?} ; HLS {hls_counts:?}",
        ts.errors,
        ts.warnings
    );
    assert!(matches!(
        t.analyze_variant(next, Some(9)),
        Err(ApiError::InvalidRequest { .. })
    ));
}

#[ma_trace::covers("SEG.TABLE.01")]
#[test]
fn segments_paged() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let id = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    wait_ready(&t.rx, id);
    wait_index(&t);
    let page = value(&t, t.segments(id, 1, 1), JobResult::into_segments);
    assert_eq!(page.total, 3);
    assert_eq!(page.rows.len(), 1);
    let row = &page.rows[0];
    assert_eq!((row.index, row.seq), (1, 1));
    assert!(!row.reconstructed);
    assert_eq!(row.duration_s, Some(2.0));
    assert!(row.size.is_some());
    let all = value(&t, t.segments(id, 0, 100), JobResult::into_segments);
    assert_eq!(all.rows.len(), 3);
    assert!(
        all.rows[2]
            .marks
            .contains(&ma_engine::api::SegmentMarkName::Discontinuity)
    );
}

#[ma_trace::covers("SEG.TABLE.03")]
#[test]
fn frame_data_has_segment() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let id = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    wait_ready(&t.rx, id);
    wait_index(&t);
    let page = value(&t, t.segments(id, 0, 3), JobResult::into_segments);
    let video = t
        .session()
        .file
        .and_then(|f| f.video)
        .expect("piste montrée");
    let first = page.rows[1].first_frame.expect("1re image du segment 1");
    let data = value(
        &t,
        t.frame_data(id, video, first),
        JobResult::into_frame_data,
    );
    let seg = data.segment.expect("segment de l'image");
    assert_eq!((seg.index, seg.seq), (1, 1));
    assert!(seg.uri.ends_with("v0/seg1.ts"), "{}", seg.uri);
}

#[ma_trace::covers("SEG.EVENT.01", "SEG.EVENT.02")]
#[test]
fn events_and_marks() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let id = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    wait_ready(&t.rx, id);
    wait_index(&t);
    let marks = value(&t, t.ott_marks(id, 1000), JobResult::into_ott_marks);
    assert_eq!(marks.boundaries.len(), 2);
    assert_eq!(marks.reconstructed.len(), 0);
    assert_ne!(marks.events.len(), 0);
    let seg1 = value(
        &t,
        t.events(id, 1, 100, Some(1), None, None),
        JobResult::into_events,
    );
    assert!(
        seg1.rows
            .iter()
            .any(|e| e.kind == ma_engine::api::EventKindName::HlsDateRange
                && e.id.as_deref() == Some("ad-1")
                && e.segment == Some(1)),
        "{:?}",
        seg1.rows
    );
    let all = value(
        &t,
        t.events(id, 1, 500, None, None, None),
        JobResult::into_events,
    );
    assert!(all.total >= seg1.total);
    // Par temps (Tâche 19) : mêmes événements, instant croissant (sans instant en dernier, `seq`
    // à égalité) ; `at_seq` rend la page qui commence à l'événement, et son rang.
    let timed = value(
        &t,
        t.events(id, 1, 500, None, Some(EventOrder::Time), None),
        JobResult::into_events,
    );
    assert_eq!(timed.total, all.total);
    let mut seqs: Vec<u64> = timed.rows.iter().map(|e| e.seq).collect();
    seqs.sort_unstable();
    assert_eq!(seqs, all.rows.iter().map(|e| e.seq).collect::<Vec<_>>());
    assert!(
        timed
            .rows
            .windows(2)
            .all(|w| match (w[0].time_s, w[1].time_s) {
                (Some(a), Some(b)) => a.total_cmp(&b).then(w[0].seq.cmp(&w[1].seq)).is_lt(),
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => w[0].seq < w[1].seq,
            }),
        "{:?}",
        timed
            .rows
            .iter()
            .map(|e| (e.seq, e.time_s))
            .collect::<Vec<_>>()
    );
    for (i, e) in timed.rows.iter().enumerate().take(12) {
        let at = value(
            &t,
            t.events(id, 1, 2, None, Some(EventOrder::Time), Some(e.seq)),
            JobResult::into_events,
        );
        assert_eq!(at.from, Some(i as u64 + 1), "{e:?}");
        assert_eq!(at.rows[0].seq, e.seq);
    }
    let none = value(
        &t,
        t.events(id, 1, 2, None, Some(EventOrder::Time), Some(all.total + 1)),
        JobResult::into_events,
    );
    assert_eq!((none.from, none.rows.len()), (None, 0));
    assert!(matches!(
        t.ott_marks(id, 0),
        Err(ApiError::InvalidRequest { .. })
    ));
}

#[ma_trace::covers("RPT.POS.01")]
#[test]
fn report_row_has_manifest_line() {
    let fx = HlsFixture::build(&main_spec());
    // `EXTINF` du segment 0 du 1080p au-delà de `EXT-X-TARGETDURATION` (2 s).
    let playlist = fx.dir().join(fx.media(0));
    let text = std::fs::read_to_string(&playlist).expect("playlist");
    let line = text
        .lines()
        .position(|l| l.starts_with("#EXTINF"))
        .expect("1re ligne de segment")
        + 1;
    std::fs::write(
        &playlist,
        text.replacen("#EXTINF:2.000,", "#EXTINF:4.000,", 1),
    )
    .expect("playlist modifiée");
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let id = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    wait_ready(&t.rx, id);
    wait_index(&t);
    let filter = ReportFilter {
        ids: vec!["hls-extinf-over-target".to_owned()],
        ..ReportFilter::default()
    };
    let page = value(
        &t,
        t.report_page(id, filter, ReportFrom::Start, 10),
        JobResult::into_report_page,
    );
    let row = page.rows.first().expect("message du manifeste");
    assert_eq!(
        row.manifest,
        Some(ManifestPos {
            playlist: ManifestRef::Variant { variant: 0 },
            line: u32::try_from(line).unwrap(),
            path: None,
        })
    );
}

/// Variante 0 de la fixture principale analysée, contrôle fini, avec deux `EXTINF` au-delà de
/// `EXT-X-TARGETDURATION` (deux lignes en message) ; sourdine après `mute_after` messages d'un
/// même type (`None` : celle des réglages par défaut).
fn two_long_extinf(
    mute_after: Option<u32>,
) -> (HlsFixture, TestServer, common::TestEngine, SessionId) {
    let fx = HlsFixture::build(&main_spec());
    let playlist = fx.dir().join(fx.media(0));
    let text = std::fs::read_to_string(&playlist).expect("playlist");
    std::fs::write(
        &playlist,
        text.replacen("#EXTINF:2.000,", "#EXTINF:4.000,", 2),
    )
    .expect("playlist modifiée");
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    if let Some(n) = mute_after {
        let s = Settings {
            report: ReportSettings { mute_after: n },
            ..t.settings()
        };
        t.set_settings(s).expect("réglages");
    }
    let id = open_main(&t, &server, &fx);
    let id = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    wait_ready(&t.rx, id);
    wait_index(&t);
    wait_control(&t, id);
    (fx, server, t, id)
}

/// Texte de l'export du rapport de `id` sous `filter`, en anglais.
fn export_text(t: &common::TestEngine, id: SessionId, filter: ReportFilter) -> String {
    let dir = tempfile::tempdir().expect("dossier");
    let path = dir.path().join("rapport.txt");
    let a = t
        .export_report(
            id,
            ReportExport {
                path: path.to_str().expect("UTF-8").to_owned(),
                format: ExportFormat::Text,
                filter,
                lang: Some(Locale::En),
            },
        )
        .expect("export");
    let end = common::wait_job(&t.rx, a.value.job, WAIT);
    assert_eq!(end.state, JobState::Done, "{end:?}");
    std::fs::read_to_string(&path).expect("export lu")
}

/// Ligne `line` de la playlist `playlist`.
fn line_of(playlist: ManifestRef, line: u32) -> ManifestPos {
    ManifestPos {
        playlist,
        line,
        path: None,
    }
}

/// Lignes de l'en-tête d'un export texte qui disent une analyse pas finie.
fn unfinished(lines: &[&str]) -> usize {
    let states = [
        "Video conformance check:",
        "Timing analysis:",
        "Buffer check:",
    ];
    lines
        .iter()
        .filter(|l| states.iter().any(|s| l.starts_with(s)))
        .count()
}

/// Filtre du rapport par ligne de manifeste (Tâche 17c) : pages, compteurs, groupes et export
/// ne gardent que les messages de cette ligne de cette playlist, combinés aux autres critères ;
/// une playlist ou une ligne sans message ne rend rien.
#[ma_trace::covers("UI.MANIFEST.01", "RPT.POS.01")]
#[test]
fn report_filters_by_manifest_line() {
    let (_fx, _server, t, id) = two_long_extinf(None);
    let page = |filter: ReportFilter| {
        value(
            &t,
            t.report_page(id, filter, ReportFrom::Start, 500),
            JobResult::into_report_page,
        )
    };
    let all = page(ReportFilter::default());
    assert!(all.total < 500, "{}", all.total);
    let over: Vec<ManifestPos> = all
        .rows
        .iter()
        .filter(|r| r.description.id == "hls-extinf-over-target")
        .filter_map(|r| r.manifest.clone())
        .collect();
    assert_eq!(over.len(), 2, "{over:?}");
    let pos = &over[0];
    let on = |extra: ReportFilter| ReportFilter {
        manifest: Some(pos.clone()),
        ..extra
    };
    let want: Vec<u64> = all
        .rows
        .iter()
        .filter(|r| r.manifest.as_ref() == Some(pos))
        .map(|r| r.seq)
        .collect();
    let got = page(on(ReportFilter::default()));
    assert_eq!(got.rows.iter().map(|r| r.seq).collect::<Vec<_>>(), want);
    assert_eq!(got.total, want.len() as u64);
    assert!(got.rows.iter().all(|r| r.manifest.as_ref() == Some(pos)));
    // L'autre ligne en message n'y est pas.
    assert!(
        got.rows
            .iter()
            .all(|r| r.manifest.as_ref() != Some(&over[1]))
    );
    let severity = got.rows[0].severity;
    let counts = value(
        &t,
        t.report_counts(id, on(ReportFilter::default())),
        JobResult::into_report_counts,
    );
    assert_eq!(
        counts.errors + counts.warnings + counts.infos,
        want.len() as u64
    );
    assert_eq!(counts.muted, 0);
    let groups = value(
        &t,
        t.report_groups(id, on(ReportFilter::default())),
        JobResult::into_report_groups,
    );
    assert_eq!(
        groups.groups.iter().map(|g| g.stored).sum::<u64>(),
        want.len() as u64
    );
    assert!(
        groups
            .groups
            .iter()
            .any(|g| g.id == "hls-extinf-over-target")
    );
    // Combiné : gravité et famille.
    let same = page(on(ReportFilter {
        severities: vec![severity],
        families: vec![FamilyName::Hls],
        ..ReportFilter::default()
    }));
    assert!(same.rows.iter().any(|r| r.seq == got.rows[0].seq));
    assert!(same.rows.iter().all(|r| r.severity == severity));
    assert_eq!(
        page(on(ReportFilter {
            families: vec![FamilyName::Transport],
            ..ReportFilter::default()
        }))
        .total,
        0
    );
    // Playlist inconnue, ligne sans message.
    for p in [
        line_of(ManifestRef::Variant { variant: 9 }, pos.line),
        line_of(pos.playlist, 100_000),
    ] {
        let none = ReportFilter {
            manifest: Some(p),
            ..ReportFilter::default()
        };
        assert_eq!(page(none.clone()).rows.len(), 0);
        let c = value(&t, t.report_counts(id, none), JobResult::into_report_counts);
        assert_eq!(c.errors + c.warnings + c.infos + c.muted, 0);
    }
    // Export texte : le filtre rappelé, une ligne par message de la ligne.
    let out = export_text(&t, id, on(ReportFilter::default()));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[2],
        // Nom de la playlist : celui de l'interface (hauteur de la variante).
        format!("Filter: line {} of 1080p", pos.line)
    );
    // Cinq lignes d'en-tête (variante en TS : heure d'arrivée), l'état de chaque analyse pas finie (contrôle
    // vidéo, timing, buffers), une vide, les titres, puis les messages.
    assert_eq!(lines.len(), 7 + unfinished(&lines) + want.len(), "{out}");
}

/// Sourdine sous le filtre par ligne (Tâche 17c, correction 1) : le 2e `EXTINF` trop long dépasse
/// le seuil (1) ; sa ligne n'a aucun message enregistré, mais ses compteurs disent l'occurrence en
/// sourdine, et chaque ligne de la marge égale ses messages enregistrés plus ceux en sourdine.
#[ma_trace::covers("UI.MANIFEST.01", "RPT.MUTE.01")]
#[test]
fn manifest_line_counts_its_muted_occurrences() {
    let (_fx, _server, t, id) = two_long_extinf(Some(1));
    let all = value(
        &t,
        t.report_page(id, ReportFilter::default(), ReportFrom::Start, 500),
        JobResult::into_report_page,
    );
    let text = value(
        &t,
        t.manifest_text(id, ManifestRef::Variant { variant: 0 }, false),
        JobResult::into_manifest_text,
    );
    let mut lines_with_messages = 0;
    let mut muted_lines = 0;
    for l in &text.lines {
        let ManifestLineKind::Original { line } = l.kind else {
            continue;
        };
        let margin = u64::from(l.errors + l.warnings + l.infos);
        if margin == 0 {
            continue;
        }
        lines_with_messages += 1;
        let pos = ManifestPos {
            playlist: ManifestRef::Variant { variant: 0 },
            line,
            path: None,
        };
        let filter = ReportFilter {
            manifest: Some(pos),
            ..ReportFilter::default()
        };
        let c = value(
            &t,
            t.report_counts(id, filter.clone()),
            JobResult::into_report_counts,
        );
        let page = value(
            &t,
            t.report_page(id, filter, ReportFrom::Start, 500),
            JobResult::into_report_page,
        );
        let stored = c.errors + c.warnings + c.infos;
        assert_eq!(page.total, stored, "ligne {line}");
        assert_eq!(page.rows.len() as u64, stored, "ligne {line}");
        // Marge = enregistrés + en sourdine : aucun plafond silencieux.
        assert_eq!(stored + c.muted, margin, "ligne {line}");
        if stored == 0 {
            muted_lines += 1;
            assert!(c.muted > 0, "ligne {line}");
        }
    }
    assert!(lines_with_messages >= 2, "{lines_with_messages}");
    // Le 2e `EXTINF` trop long : sa ligne n'a que l'occurrence en sourdine.
    assert!(muted_lines >= 1, "{muted_lines}");
    let over = all
        .rows
        .iter()
        .filter(|r| r.description.id == "hls-extinf-over-target")
        .count();
    assert_eq!(over, 1);
}

#[ma_trace::covers("HLS.CHECK.15")]
#[test]
fn analyze_variant_keeps_running_control() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    // Contrôle retenu par une faute levée à la main (et non par un délai) : il tourne encore
    // quand la variante est analysée, quelle que soit la charge de la machine (l'ouverture
    // pouvait durer plus que les 9 segments à 100 ms de l'ancienne version du test).
    let held = fx.segment(3, 2);
    server.fault(&held, Fault::Hold);
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    assert_eq!(control_state(&t, id), Some(RunState::Running));
    let next = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    wait_ready(&t.rx, next);
    assert_eq!(control_state(&t, next), Some(RunState::Running));
    server.clear_faults(&held);
    // Jamais annulé par le changement de variante : il finit.
    assert_eq!(wait_control(&t, next), RunState::Complete);
}

#[ma_trace::covers("SEG.TABLE.01")]
#[test]
fn analyze_variant_never_rereads_playlists() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let playlists = |s: &TestServer| {
        s.requests()
            .iter()
            .filter(|(_, path, _)| Path::new(path).extension().is_some_and(|e| e == "m3u8"))
            .count()
    };
    let before = playlists(&server);
    let next = t.analyze_variant(id, Some(1)).expect("analyze_variant");
    wait_ready(&t.rx, next);
    let next = t.analyze_variant(next, Some(0)).expect("analyze_variant");
    wait_ready(&t.rx, next);
    assert_eq!(playlists(&server), before);
}

/// Revue de la tâche 16 (N6, Ruling 27) : `analyze_variant` sans variante revient au manifeste seul
/// sur le même état : aucune variante analysée, aucune playlist relue, contrôle de fond gardé.
#[test]
fn analyze_variant_none_returns_to_the_manifest_keeping_control() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    for v in [0, 1, 3] {
        for k in 0..3 {
            server.fault(
                &fx.segment(v, k),
                Fault::Latency(Duration::from_millis(100)),
            );
        }
    }
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let playlists = |s: &TestServer| {
        s.requests()
            .iter()
            .filter(|(_, path, _)| Path::new(path).extension().is_some_and(|e| e == "m3u8"))
            .count()
    };
    let before = playlists(&server);
    let next = t.analyze_variant(id, Some(0)).expect("variante");
    wait_ready(&t.rx, next);
    let back = t.analyze_variant(next, None).expect("retour au manifeste");
    wait_ready(&t.rx, back);
    let s = value(&t, t.structure(back), JobResult::into_structure);
    assert!(matches!(s.root.kind, NodeKind::Manifest { .. }));
    assert!(
        s.root
            .children
            .iter()
            .all(|c| !matches!(c.kind, NodeKind::Variant { analyzed: true, .. })),
        "aucune variante analysée"
    );
    assert_eq!(playlists(&server), before, "aucune playlist relue");
    // Contrôle de fond jamais annulé par les changements de session.
    assert_eq!(wait_control(&t, back), RunState::Complete);
}

/// Idem sur une session dérivée encore en ouverture : l'attente est annulée, la reconstitution du
/// contrôle n'est pas arrêtée.
#[test]
fn analyze_variant_none_on_opening_session_cancels_only_the_wait() {
    let fx = HlsFixture::build(&two_window_spec());
    let server = TestServer::start(fx.dir().to_owned());
    for k in (0..4).chain(7..10) {
        server.fault(&fx.segment(0, k), Fault::Stall);
    }
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let next = t.reconstruct(id, 0).expect("reconstruct");
    std::thread::sleep(Duration::from_millis(100));
    let back = t
        .analyze_variant(next, None)
        .expect("retour au manifeste en ouverture");
    wait_ready(&t.rx, back);
    assert!(matches!(t.close(next), Err(ApiError::SessionClosed { .. })));
    let s = value(&t, t.structure(back), JobResult::into_structure);
    assert!(matches!(s.root.kind, NodeKind::Manifest { .. }));
    assert_ne!(control_state(&t, back), Some(RunState::Cancelled));
    t.close(back).expect("close");
}

#[ma_trace::covers("HLS.CHECK.07")]
#[test]
fn variants_summary_and_alignment() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    assert_eq!(wait_control(&t, id), RunState::Complete);
    let summary = value(&t, t.variants(id), JobResult::into_variants);
    assert_eq!(summary.variants.len(), 4);
    assert_eq!(summary.renditions.len(), 1);
    assert_eq!(summary.variants[2].error.as_deref(), Some("404"));
    assert_eq!(summary.variants[0].label, "1920x1080");
    let page = value(
        &t,
        t.segment_alignment(id, 0, 100),
        JobResult::into_segment_alignment,
    );
    assert_eq!(page.total, 3);
    let col = page
        .variants
        .iter()
        .position(|&v| v == 3)
        .expect("colonne du 180p");
    for row in &page.rows {
        for (k, out) in row.out_of_tolerance.iter().enumerate() {
            assert_eq!(
                *out,
                k == col && row.seq == 1,
                "séquence {} colonne {k} : {:?}",
                row.seq,
                row.offsets_ms
            );
        }
    }
    let off = page.rows[1].offsets_ms[col].expect("écart mesuré");
    assert!((off - 40.0).abs() < 1.0, "écart {off} ms");
    assert_eq!(summary.variants[3].misaligned, 1);
    // Tolérance de 50 ms : plus rien hors tolérance.
    let mut s = t.settings();
    s.ott = Some(OttSettings {
        align_tolerance_ms: 50,
        ..OttSettings::default()
    });
    t.set_settings(s).expect("réglages");
    let page = value(
        &t,
        t.segment_alignment(id, 0, 100),
        JobResult::into_segment_alignment,
    );
    assert!((page.tolerance_ms - 50.0).abs() < f64::EPSILON);
    assert!(
        page.rows
            .iter()
            .all(|r| r.out_of_tolerance.iter().all(|o| !o))
    );
}

/// Variante unique de 10 segments dont la playlist ne liste que 4 à 6 ; segment 0 absent du
/// serveur (la reconstitution s'arrête au 1).
fn window_spec(live: bool) -> HlsSpec {
    let mut spec = HlsSpec::new("ts_ref", 1, 10);
    spec.variants[0].resolution = Some((1280, 720));
    spec.window = Some((4, 6));
    spec.removed = vec![(0, 0)];
    spec.live = live;
    spec
}

#[ma_trace::covers("HLS.RECON.07")]
#[test]
fn manifest_text_marks_reconstructed() {
    let fx = HlsFixture::build(&window_spec(true));
    let server = TestServer::start(fx.dir().to_owned());
    let t = engine_with_ffmpeg();
    let id = t
        .open_url(server.url(fx.master()).as_str())
        .expect("open_url");
    wait_ready(&t.rx, id);
    let id = t.reconstruct(id, 0).expect("reconstruct");
    wait_ready(&t.rx, id);
    let text = value(
        &t,
        t.manifest_text(id, ManifestRef::Variant { variant: 0 }, false),
        JobResult::into_manifest_text,
    );
    let original = std::fs::read_to_string(fx.dir().join(fx.media(0))).expect("playlist");
    let kept: Vec<&str> = text
        .lines
        .iter()
        .filter(|l| matches!(l.kind, ManifestLineKind::Original { .. }))
        .map(|l| l.text.as_str())
        .collect();
    assert_eq!(kept, original.lines().collect::<Vec<_>>());
    let recon = text
        .lines
        .iter()
        .filter(|l| matches!(l.kind, ManifestLineKind::Reconstructed { .. }))
        .count();
    assert_eq!(recon, 12, "6 paires de lignes reconstituées");
    let page = value(&t, t.segments(id, 0, 100), JobResult::into_segments);
    let flags: Vec<(u64, bool)> = page.rows.iter().map(|r| (r.seq, r.reconstructed)).collect();
    let want: Vec<(u64, bool)> = (1..=9).map(|s| (s, !(4..=6).contains(&s))).collect();
    assert_eq!(flags, want);
    let marks = value(&t, t.ott_marks(id, 1000), JobResult::into_ott_marks);
    assert_eq!(marks.reconstructed.len(), 2, "{:?}", marks.reconstructed);
}

#[ma_trace::covers("HLS.RECON.04")]
#[test]
fn reconstruct_on_demand_for_vod() {
    let fx = HlsFixture::build(&window_spec(false));
    let server = TestServer::start(fx.dir().to_owned());
    let t = engine_with_ffmpeg();
    let id = t
        .open_url(server.url(fx.master()).as_str())
        .expect("open_url");
    wait_ready(&t.rx, id);
    let listed = value(&t, t.segments(id, 0, 100), JobResult::into_segments);
    assert_eq!(listed.total, 3);
    let id = t.reconstruct(id, 0).expect("reconstruct");
    wait_ready(&t.rx, id);
    let page = value(&t, t.segments(id, 0, 100), JobResult::into_segments);
    assert!(page.total > 3, "{} segments", page.total);
    assert!(page.rows.iter().any(|r| r.reconstructed));
}

#[test]
fn open_url_plain_ts_segment() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    let id = t
        .open_url(server.url(&fx.segment(0, 0)).as_str())
        .expect("open_url");
    wait_ready(&t.rx, id);
    let s = value(&t, t.structure(id), JobResult::into_structure);
    assert!(matches!(s.root.kind, NodeKind::TransportStream { .. }));
    assert!(matches!(
        t.segments(id, 0, 10),
        Err(ApiError::Unsupported { .. })
    ));
    assert!(matches!(
        t.open_url("ftp://example.invalid/x.m3u8"),
        Err(ApiError::InvalidRequest { .. })
    ));
}

#[test]
fn open_local_manifest_is_a_manifest_session() {
    let fx = HlsFixture::build(&main_spec());
    let t = engine_with_ffmpeg();
    let id = t.open(&fx.dir().join(fx.master()), None);
    wait_ready(&t.rx, id);
    let s = value(&t, t.structure(id), JobResult::into_structure);
    assert!(matches!(s.root.kind, NodeKind::Manifest { .. }));
    let next = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    wait_ready(&t.rx, next);
    wait_index(&t);
    // Messages de cohérence (écrits à la fin de l'indexation) gardés dans l'analyse `Manifest`
    // ouverte avant l'indexation (H9).
    let counts = value(
        &t,
        t.report_page(
            next,
            ReportFilter {
                ids: vec!["hls-scte35-not-declared".to_owned()],
                ..ReportFilter::default()
            },
            ReportFrom::Start,
            10,
        ),
        JobResult::into_report_page,
    );
    assert!(counts.total > 0, "messages de cohérence visibles");
    wait_control(&t, next);
    let again = value(
        &t,
        t.report_page(
            next,
            ReportFilter {
                ids: vec!["hls-scte35-not-declared".to_owned()],
                ..ReportFilter::default()
            },
            ReportFrom::Start,
            10,
        ),
        JobResult::into_report_page,
    );
    assert_eq!(
        again.total, counts.total,
        "toujours visibles après le contrôle"
    );
}

#[ma_trace::covers("NET.CANCEL.01")]
#[test]
fn close_during_stall_under_500ms() {
    let fx = HlsFixture::build(&main_spec());
    let server = TestServer::start(fx.dir().to_owned());
    server.fault(&fx.media(1), Fault::Stall);
    let t = engine_with_ffmpeg();
    let id = t
        .open_url(server.url(fx.master()).as_str())
        .expect("open_url");
    // La lecture du manifeste est figée sur la playlist du 720p.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(threads_named("ma-session"), 1);
    let start = Instant::now();
    t.close(id).expect("close");
    while threads_named("ma-session") > 0 {
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "fil de la session encore en vie"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[ma_trace::covers("NET.CANCEL.01", "HLS.CHECK.15")]
#[test]
fn close_stops_control_under_500ms() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    for v in [0, 1, 3] {
        for k in 0..3 {
            server.fault(&fx.segment(v, k), Fault::Stall);
        }
    }
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    assert_eq!(threads_named("ma-manifest"), 1);
    let start = Instant::now();
    t.close(id).expect("close");
    while threads_named("ma-manifest") > 0 {
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "contrôle encore en vie"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[ma_trace::covers("WORK.EMPTY.01")]
#[test]
fn workspace_usage_and_empty() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let usage = t.workspace_usage().expect("usage");
    assert!(!usage.can_empty);
    assert!(usage.used_bytes > 0);
    assert_eq!(usage.max_bytes, Some(20_480 << 20));
    assert!(matches!(
        t.empty_workspace(),
        Err(ApiError::Workspace { .. })
    ));
    t.close(id).expect("close");
    assert!(t.workspace_usage().expect("usage").can_empty);
    // La base de la session fermée est supprimée par `ma-reaper` : vidage permis ensuite.
    let deadline = Instant::now() + WAIT;
    let summary = loop {
        match t.empty_workspace() {
            Ok(s) => break s,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("vidage : {e:?}"),
        }
    };
    let _ = summary;
}

#[ma_trace::covers("NET.HTTP.04", "WORK.MAX.01")]
#[test]
fn settings_bounds_network() {
    let t = engine_with_ffmpeg();
    let s = Settings {
        network: Some(NetworkSettings {
            connect_timeout_ms: 5,
            ..NetworkSettings::default()
        }),
        workspace: Some(ma_engine::api::WorkspaceSettings { max_size_mib: 1 }),
        ..t.settings()
    };
    let kept = t.set_settings(s).expect("réglages");
    assert_eq!(kept.network.expect("réseau").connect_timeout_ms, 100);
    assert_eq!(kept.workspace.expect("espace").max_size_mib, 1024);
    assert!(
        t.lifecycle()
            .messages
            .iter()
            .any(|m| m.message.id == "settings-clamped")
    );
    // Borne appliquée tout de suite à l'espace de travail.
    assert_eq!(
        t.workspace_usage().expect("usage").max_bytes,
        Some(1024 << 20)
    );
}

#[ma_trace::covers("NET.TLS.02")]
#[test]
fn insecure_event_once() {
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.variants[0].resolution = Some((1280, 720));
    let fx = HlsFixture::build(&spec);
    let (server, _ca) = TestServer::start_tls(fx.dir().to_owned());
    let t = engine_with_ffmpeg();
    let mut s = t.settings();
    s.network = Some(NetworkSettings {
        insecure_tls: true,
        ..NetworkSettings::default()
    });
    t.set_settings(s).expect("réglages");
    let id = t
        .open_url(server.url(fx.master()).as_str())
        .expect("open_url");
    // `Ready` est émis avant le relevé des connexions non vérifiées, fait par un autre fil : la
    // session prête et l'index complet n'annoncent pas l'événement, il est attendu pour lui-même.
    // Un doublon éventuel est ensuite guetté pendant `extra`.
    let extra = Duration::from_millis(500);
    let mut deadline = Instant::now() + WAIT;
    let mut tls = 0;
    let mut ready = false;
    let mut settled = false;
    while Instant::now() < deadline {
        if !settled && ready && tls > 0 && t.session().file.is_some_and(|f| f.index.complete) {
            settled = true;
            deadline = Instant::now() + extra;
        }
        if let Some(e) = t.rx.recv_timeout(Duration::from_millis(50)) {
            match e {
                Event::TlsInsecure { session, .. } if session == id => tls += 1,
                Event::Session {
                    session: Some(s),
                    state,
                    error,
                } if s == id => {
                    assert_ne!(state, SessionState::Failed, "{error:?}");
                    ready |= state == SessionState::Ready;
                }
                _ => {}
            }
        }
    }
    assert_eq!(tls, 1, "un seul événement par hôte");
    assert!(settled, "session prête : {ready}, index non complet");
    // Le message est validé au rapport par lots, après l'événement.
    let deadline = Instant::now() + WAIT;
    let total = loop {
        let page = value(
            &t,
            t.report_page(
                id,
                ReportFilter {
                    ids: vec!["net-tls-insecure".to_owned()],
                    ..ReportFilter::default()
                },
                ReportFrom::Start,
                10,
            ),
            JobResult::into_report_page,
        );
        if page.total > 0 || Instant::now() > deadline {
            break page.total;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(total, 1);
}

/// Playlist média de la variante 0 de `fx`, URI de segment `k` remplacée par `uri(k, écrite)`.
fn rewritten_media(fx: &HlsFixture, uri: impl Fn(usize, &str) -> String) -> String {
    let text = std::fs::read_to_string(fx.dir().join(fx.media(0))).expect("playlist");
    let mut k = 0;
    let mut out = String::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            out.push_str(line);
        } else {
            out.push_str(&uri(k, line));
            k += 1;
        }
        out.push('\n');
    }
    out
}

/// Comme [`wait_ready`], chaque événement reçu gardé (en `Debug`) dans `seen`.
fn wait_ready_seen(rx: &EventReceiver, id: SessionId, seen: &mut Vec<String>) {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e = rx
            .recv_timeout(left)
            .unwrap_or_else(|| panic!("session {id:?} pas prête en {WAIT:?}"));
        seen.push(format!("{e:?}"));
        if let Event::Session {
            session: Some(s),
            state,
            error,
        } = e
            && s == id
        {
            assert_ne!(state, SessionState::Failed, "échec : {error:?}");
            if state == SessionState::Ready {
                return;
            }
        }
    }
}

/// Export du rapport de `id` (tous les messages) au format `format`, en anglais.
fn export_all(t: &common::TestEngine, id: SessionId, format: ExportFormat) -> String {
    let dir = tempfile::tempdir().expect("dossier");
    let path = dir.path().join("rapport");
    let a = t
        .export_report(
            id,
            ReportExport {
                path: path.to_str().expect("UTF-8").to_owned(),
                format,
                filter: ReportFilter::default(),
                lang: Some(Locale::En),
            },
        )
        .expect("export");
    let end = common::wait_job(&t.rx, a.value.job, WAIT);
    assert_eq!(end.state, JobState::Done, "{end:?}");
    std::fs::read_to_string(&path).expect("export lu")
}

/// Identifiants `user:s3cr3t@` présents dans `s`.
fn assert_credentials(s: &str) {
    assert!(s.contains("user:s3cr3t@"), "identifiants attendus : {s}");
}

/// Rapport de `id` tel qu'on le montre : page, export texte et CSV ; les trois messages qui
/// citent une URI y portent les identifiants tels qu'écrits ou résolus.
fn check_report_shows_credentials(t: &common::TestEngine, id: SessionId) {
    let page = value(
        t,
        t.report_page(id, ReportFilter::default(), ReportFrom::Start, 500),
        JobResult::into_report_page,
    );
    for (want, shown) in [
        ("hls-encrypted", "user:s3cr3t@127.0.0.1"),
        ("hls-invalid-uri", "http://user:s3cr3t@[bad/k.bin"),
        ("hls-malformed-attribute", "https://user:s3cr3t@h.example/x"),
    ] {
        let row = page
            .rows
            .iter()
            .find(|r| r.description.id == want)
            .unwrap_or_else(|| panic!("{want} absent : {page:?}"));
        let row = format!("{row:?}");
        assert!(row.contains(shown), "{want} : {shown} attendu : {row}");
    }
    let encrypted = page
        .rows
        .iter()
        .find(|r| r.description.id == "hls-encrypted")
        .expect("hls-encrypted");
    assert!(
        format!("{encrypted:?}").contains("key.bin"),
        "{encrypted:?}"
    );
    for format in [ExportFormat::Text, ExportFormat::Csv] {
        let export = export_all(t, id, format);
        assert!(export.contains("key.bin"), "{export}");
        assert!(export.contains("http://user:s3cr3t@[bad/k.bin"), "{export}");
        assert!(
            export.contains("https://user:s3cr3t@h.example/x"),
            "{export}"
        );
    }
}

/// Décision du porteur (2026-12-22, M8b Tâche 0b ; remplace la règle de M8a « jamais
/// d'identifiants montrés ») : l'outil sert au diagnostic, une URL saisie avec `user:pass@` les
/// garde partout où elle est montrée — texte des playlists (lignes d'origine et reconstituées),
/// URI de la playlist, segments, chemin de la session, rapport (clé AES-128 relative résolue
/// contre la base à identifiants, URI illisible, attribut fautif), exports texte et CSV,
/// événements (`scheme`, `id`).
#[test]
fn credentials_shown_as_entered() {
    let mut spec = window_spec(true);
    spec.variants[0].key = Some(ma_testkit::hls::HlsKeySpec {
        method: "AES-128".to_owned(),
        keyformat: None,
    });
    spec.tags = vec![
        // URI illisible (hôte IPv6 non fermé) portant des identifiants : `hls-invalid-uri`.
        (
            6,
            "#EXT-X-KEY:METHOD=AES-128,URI=\"http://user:s3cr3t@[bad/k.bin\"".to_owned(),
        ),
        // Attribut répété : `hls-malformed-attribute` avec la valeur brute.
        (
            6,
            "#EXT-X-DATERANGE:ID=\"d\",START-DATE=\"2026-01-01T00:00:00Z\",X-COM-URI=\"a\",\
             X-COM-URI=\"https://user:s3cr3t@h.example/x\""
                .to_owned(),
        ),
        // Événement dont la classe et l'identifiant sont des URL à identifiants.
        (
            6,
            "#EXT-X-DATERANGE:ID=\"https://user:s3cr3t@ads.example/id\",\
             CLASS=\"https://user:s3cr3t@ads.example/class\",\
             START-DATE=\"2026-01-01T00:00:00Z\""
                .to_owned(),
        ),
    ];
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_owned());
    let t = engine_with_ffmpeg();
    let mut url = server.url(fx.master());
    url.set_username("user").expect("identifiant");
    url.set_password(Some("s3cr3t")).expect("mot de passe");
    let mut events = Vec::new();
    let id = t.open_url(url.as_str()).expect("open_url");
    wait_ready_seen(&t.rx, id, &mut events);
    assert_credentials(&format!("{:?}", t.session()));
    let id = t.reconstruct(id, 0).expect("reconstruct");
    wait_ready_seen(&t.rx, id, &mut events);
    wait_control(&t, id);
    let text = value(
        &t,
        t.manifest_text(id, ManifestRef::Variant { variant: 0 }, false),
        JobResult::into_manifest_text,
    );
    assert_credentials(&text.uri);
    let recon: Vec<&str> = text
        .lines
        .iter()
        .filter(|l| matches!(l.kind, ManifestLineKind::Reconstructed { .. }))
        .map(|l| l.text.as_str())
        .collect();
    assert!(
        recon
            .iter()
            .any(|l| l.starts_with("http") && l.contains("user:s3cr3t@")),
        "{recon:?}"
    );
    // Lignes d'origine : le texte reçu, octet pour octet.
    for tag in &spec.tags {
        assert!(
            text.lines.iter().any(|l| l.text == tag.1),
            "{} absent : {:?}",
            tag.1,
            text.lines
        );
    }
    let page = value(&t, t.segments(id, 0, 100), JobResult::into_segments);
    assert_ne!(page.rows.len(), 0);
    for r in &page.rows {
        assert_credentials(&r.uri);
    }
    assert_credentials(&format!("{:?}", t.session()));
    check_report_shows_credentials(&t, id);
    let ev = value(
        &t,
        t.events(id, 0, 500, None, None, None),
        JobResult::into_events,
    );
    let ad = ev
        .rows
        .iter()
        .find(|e| e.id.as_deref() == Some("https://user:s3cr3t@ads.example/id"))
        .unwrap_or_else(|| panic!("événement attendu : {ev:?}"));
    assert_eq!(
        ad.scheme.as_deref(),
        Some("https://user:s3cr3t@ads.example/class")
    );
}

/// Décision du porteur (2026-12-22, M8b Tâche 0b) : l'échec d'ouverture d'une URL à
/// identifiants (statut HTTP, hôte injoignable) est rendu avec l'URL telle que saisie — erreur
/// de l'événement de session et chemin de la session.
#[test]
fn credentials_shown_in_failures() {
    let dir = tempfile::tempdir().expect("dossier");
    let server = TestServer::start(dir.path().to_owned());
    let t = engine_with_ffmpeg();
    // Port fermé : réservé puis libéré.
    let closed = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("port")
        .local_addr()
        .expect("adresse")
        .port();
    let urls = [
        format!(
            "http://user:s3cr3t@127.0.0.1:{}/absent.m3u8?token=t0k",
            server.port()
        ),
        format!("http://user:s3cr3t@127.0.0.1:{closed}/x.m3u8?token=t0k"),
    ];
    for u in &urls {
        let id = t.open_url(u).expect("open_url");
        let deadline = Instant::now() + WAIT;
        let mut failed = None;
        while failed.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            let e =
                t.rx.recv_timeout(left)
                    .unwrap_or_else(|| panic!("pas d'échec en {WAIT:?}"));
            if let Event::Session {
                session: Some(s),
                state: SessionState::Failed,
                error,
            } = e
                && s == id
            {
                failed = Some(error);
            }
        }
        let error = failed.flatten().expect("erreur rendue");
        let shown = format!("{error:?}");
        assert!(shown.contains(u.as_str()), "{u} attendu : {shown}");
        assert!(format!("{:?}", t.session()).contains(u.as_str()));
    }
}

/// Règle d'origine par playlist (décision 11) : sous un maître **local**, une playlist média lue
/// en HTTP ne désigne pas de fichier local ; son segment `file://` est refusé sans être lu
/// (`refused`), les autres segments restent lisibles.
#[test]
fn http_playlist_under_local_master_cannot_cite_a_file() {
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.variants[0].resolution = Some((1280, 720));
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_owned());
    let local = url::Url::from_file_path(fx.dir().join(fx.segment(0, 0))).expect("URL de fichier");
    let base = server.url("v0/");
    let media = rewritten_media(&fx, |k, line| {
        if k == 0 {
            local.to_string()
        } else {
            base.join(line).expect("URI").to_string()
        }
    });
    std::fs::write(fx.dir().join("evil.m3u8"), media).expect("playlist");
    let master = format!(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000000,RESOLUTION=1280x720\n{}\n",
        server.url("evil.m3u8")
    );
    let path = fx.dir().join("local_master.m3u8");
    std::fs::write(&path, master).expect("maître");
    let t = engine_with_ffmpeg();
    let id = t.open(&path, None);
    wait_ready(&t.rx, id);
    let page = value(&t, t.segments(id, 0, 10), JobResult::into_segments);
    assert_eq!(page.rows.len(), 3);
    assert_eq!(
        page.rows[0].error.as_deref(),
        Some("refused"),
        "{:?}",
        page.rows[0]
    );
    // URI d'origine montrée, jamais le schéma interne du refus ; état `missing` dès la table.
    assert_eq!(page.rows[0].uri, local.to_string());
    assert_eq!(
        page.rows[0].state,
        ma_engine::api::SegmentStateName::Missing
    );
    let all = serde_json::to_string(&page).expect("JSON");
    assert!(!all.contains("x-ma-refused"), "{all}");
    // Le fichier local n'est jamais servi : aucune requête ne le vise non plus.
    assert!(
        server
            .requests()
            .iter()
            .all(|(_, p, _)| !p.ends_with("seg0.ts")),
        "segment 0 demandé"
    );
}

/// Revue de sécurité (tâche 14) : un hôte contacté seulement par le contrôle de fond (session du
/// manifeste seul, sans indexation de variante) est signalé non vérifié (événement et message).
#[test]
fn insecure_host_reached_by_the_control_only_is_reported() {
    let mut spec = HlsSpec::new("ts_ref", 2, 3);
    spec.variants[0].resolution = Some((1280, 720));
    spec.variants[1].resolution = Some((640, 360));
    let fx = HlsFixture::build(&spec);
    let plain = TestServer::start(fx.dir().to_owned());
    let (tls, _ca) = TestServer::start_tls(fx.dir().to_owned());
    let mut secure = tls.url("v0/");
    secure.set_host(Some("localhost")).expect("hôte");
    let media = rewritten_media(&fx, |_, line| secure.join(line).expect("URI").to_string());
    std::fs::write(fx.dir().join("ctl.m3u8"), media).expect("playlist");
    let master = format!(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720\n{0}\n\
         #EXT-X-STREAM-INF:BANDWIDTH=1000000,RESOLUTION=640x360\n{0}\n",
        plain.url("ctl.m3u8")
    );
    let path = fx.dir().join("ctl_master.m3u8");
    std::fs::write(&path, master).expect("maître");
    let t = engine_with_ffmpeg();
    let mut s = t.settings();
    s.network = Some(NetworkSettings {
        insecure_tls: true,
        ..NetworkSettings::default()
    });
    t.set_settings(s).expect("réglages");
    let id = t.open(&path, None);
    let deadline = Instant::now() + WAIT;
    let mut hosts = Vec::new();
    let mut ready = false;
    while Instant::now() < deadline
        && !(ready && control_state(&t, id).is_some_and(|s| s != RunState::Running))
    {
        if let Some(e) = t.rx.recv_timeout(Duration::from_millis(50)) {
            match e {
                Event::TlsInsecure { session, host } if session == id => hosts.push(host),
                Event::Session {
                    session: Some(s),
                    state,
                    error,
                } if s == id => {
                    assert_ne!(state, SessionState::Failed, "{error:?}");
                    ready |= state == SessionState::Ready;
                }
                _ => {}
            }
        }
    }
    // Derniers événements après la fin du contrôle.
    while let Some(e) = t.rx.recv_timeout(Duration::from_millis(200)) {
        if let Event::TlsInsecure { session, host } = e
            && session == id
        {
            hosts.push(host);
        }
    }
    assert!(ready);
    let s = value(&t, t.structure(id), JobResult::into_structure);
    assert!(
        matches!(s.root.kind, NodeKind::Manifest { .. }),
        "manifeste seul"
    );
    assert_eq!(hosts, vec!["localhost".to_owned()]);
    let page = value(
        &t,
        t.report_page(
            id,
            ReportFilter {
                ids: vec!["net-tls-insecure".to_owned()],
                ..ReportFilter::default()
            },
            ReportFrom::Start,
            10,
        ),
        JobResult::into_report_page,
    );
    assert_eq!(page.total, 1);
}

/// Revue de sécurité (tâche 14) : une URL simple (segment TS, sans manifeste) servie en TLS non
/// vérifié est signalée comme une session de manifeste (relevé indépendant du manifeste).
#[test]
fn insecure_plain_url_is_reported() {
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.variants[0].resolution = Some((1280, 720));
    let fx = HlsFixture::build(&spec);
    let (server, _ca) = TestServer::start_tls(fx.dir().to_owned());
    let t = engine_with_ffmpeg();
    let mut s = t.settings();
    s.network = Some(NetworkSettings {
        insecure_tls: true,
        ..NetworkSettings::default()
    });
    t.set_settings(s).expect("réglages");
    let id = t
        .open_url(server.url(&fx.segment(0, 0)).as_str())
        .expect("open_url");
    let deadline = Instant::now() + WAIT;
    let mut tls = 0;
    while Instant::now() < deadline && !t.session().file.is_some_and(|f| f.index.complete) {
        if let Some(Event::TlsInsecure { session, .. }) =
            t.rx.recv_timeout(Duration::from_millis(50))
            && session == id
        {
            tls += 1;
        }
    }
    while let Some(e) = t.rx.recv_timeout(Duration::from_millis(200)) {
        if let Event::TlsInsecure { session, .. } = e
            && session == id
        {
            tls += 1;
        }
    }
    assert_eq!(tls, 1);
    let page = value(
        &t,
        t.report_page(
            id,
            ReportFilter {
                ids: vec!["net-tls-insecure".to_owned()],
                ..ReportFilter::default()
            },
            ReportFrom::Start,
            10,
        ),
        JobResult::into_report_page,
    );
    assert_eq!(page.total, 1);
}

/// Deux variantes VOD de `ts_ref`, 10 segments, fenêtre listée 4 à 6 (segments 0 à 3 et 7 à 9
/// à reconstituer) ; le contrôle de fond reste en vie tant que les segments listés de la
/// variante 1 sont figés.
fn two_window_spec() -> HlsSpec {
    let mut spec = HlsSpec::new("ts_ref", 2, 10);
    spec.variants[0].resolution = Some((1280, 720));
    spec.variants[1].resolution = Some((640, 360));
    spec.window = Some((4, 6));
    spec
}

/// Attend la fin du fil `ma-manifest` (contrôle arrêté) en moins de 500 ms après `start`.
fn control_stops_within(start: Instant) {
    while threads_named("ma-manifest") > 0 {
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "contrôle encore en vie après {:?}",
            start.elapsed()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Revue de la tâche 14 (C1) : une session dérivée (`reconstruct`) fermée pendant sa
/// reconstitution (réseau figé) arrête le contrôle de fond en moins de 500 ms.
#[test]
fn close_during_reconstruct_stops_control() {
    let fx = HlsFixture::build(&two_window_spec());
    let server = TestServer::start(fx.dir().to_owned());
    for k in (0..4).chain(7..10) {
        server.fault(&fx.segment(0, k), Fault::Stall);
    }
    for k in 4..7 {
        server.fault(&fx.segment(1, k), Fault::Stall);
    }
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    assert_eq!(threads_named("ma-manifest"), 1);
    let next = t.reconstruct(id, 0).expect("reconstruct");
    // Reconstitution figée sur les segments non listés de la variante 0.
    std::thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    t.close(next).expect("close");
    control_stops_within(start);
}

/// Revue de la tâche 14 (C1) : une session dérivée qui échoue avant d'ouvrir sa variante
/// (client réseau impossible : fichier d'autorités absent), puis fermée, arrête le contrôle.
#[test]
fn close_after_failed_derived_session_stops_control() {
    let fx = HlsFixture::build(&two_window_spec());
    let server = TestServer::start(fx.dir().to_owned());
    for k in 4..7 {
        server.fault(&fx.segment(1, k), Fault::Stall);
    }
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    assert_eq!(threads_named("ma-manifest"), 1);
    let mut s = t.settings();
    s.network = Some(NetworkSettings {
        ca_file: Some("/nonexistent/ca.pem".to_owned()),
        ..NetworkSettings::default()
    });
    t.set_settings(s).expect("réglages");
    let next = t.reconstruct(id, 0).expect("reconstruct");
    let deadline = Instant::now() + WAIT;
    loop {
        assert!(Instant::now() < deadline, "session dérivée jamais en échec");
        if let Some(Event::Session {
            session: Some(s),
            state: SessionState::Failed,
            ..
        }) = t.rx.recv_timeout(Duration::from_millis(50))
            && s == next
        {
            break;
        }
    }
    let start = Instant::now();
    t.close(next).expect("close");
    control_stops_within(start);
}

/// Revue de la tâche 14 (C1) : pendant l'ouverture d'une session dérivée, les requêtes du
/// manifeste répondent (jamais `NotOtt`).
#[test]
fn derived_session_answers_manifest_requests_while_opening() {
    let fx = HlsFixture::build(&two_window_spec());
    let server = TestServer::start(fx.dir().to_owned());
    for k in (0..4).chain(7..10) {
        server.fault(&fx.segment(0, k), Fault::Stall);
    }
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let next = t.reconstruct(id, 0).expect("reconstruct");
    std::thread::sleep(Duration::from_millis(100));
    assert!(t.variants(next).is_ok(), "{:?}", t.variants(next));
    assert!(t.manifest_text(next, ManifestRef::Master, false).is_ok());
    assert!(t.segment_alignment(next, 0, 10).is_ok());
    let s = value(&t, t.structure(next), JobResult::into_structure);
    assert!(matches!(s.root.kind, NodeKind::Manifest { .. }));
    // Revue de la tâche 16 (C1, Ruling 26) : la variante demandée attend sa reconstitution, elle
    // n'est pas encore « analysée ».
    assert!(
        s.root
            .children
            .iter()
            .all(|c| !matches!(c.kind, NodeKind::Variant { analyzed: true, .. })),
        "aucune variante analysée pendant l'attente"
    );
    t.close(next).expect("close");
}

/// Revue de la tâche 16 (N2) : annuler l'attente d'une variante = `analyze_variant` sur la session
/// dérivée encore en ouverture : accepté, il règle l'attente précédente (session fermée) et rouvre
/// la variante d'avant sur le même manifeste (contrôle de fond gardé).
#[test]
fn analyze_variant_on_opening_derived_session_cancels_the_wait() {
    let fx = HlsFixture::build(&two_window_spec());
    let server = TestServer::start(fx.dir().to_owned());
    for k in (0..4).chain(7..10) {
        server.fault(&fx.segment(0, k), Fault::Stall);
    }
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let next = t.reconstruct(id, 0).expect("reconstruct");
    std::thread::sleep(Duration::from_millis(100));
    let back = t
        .analyze_variant(next, Some(0))
        .expect("analyze_variant sur la session en ouverture");
    assert_ne!(back, next);
    wait_ready(&t.rx, back);
    assert!(
        matches!(t.close(next), Err(ApiError::SessionClosed { .. })),
        "la session en attente est fermée"
    );
    let s = value(&t, t.structure(back), JobResult::into_structure);
    let v0 = find(&s.root, "variant:0").expect("variante 0");
    assert!(matches!(v0.kind, NodeKind::Variant { analyzed: true, .. }));
    t.close(back).expect("close");
}

/// Revue de la tâche 14 (I1) : variante SAMPLE-AES : piste montrée, fenêtre d'images et choix
/// de piste permis (index du TS) ; image et syntaxe refusées.
#[ma_trace::covers("HLS.ENC.01")]
#[test]
fn sample_aes_variant_is_navigable_never_decoded() {
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.variants[0].resolution = Some((1280, 720));
    spec.variants[0].key = Some(ma_testkit::hls::HlsKeySpec {
        method: "SAMPLE-AES".into(),
        keyformat: None,
    });
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_owned());
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    wait_index(&t);
    let file = t.session().file.expect("fichier");
    let video = file.video.expect("piste montrée");
    assert!(
        file.videos
            .iter()
            .any(|v| v.video == video && v.published > 0)
    );
    let window = value(
        &t,
        t.frames_window(id, video, ma_engine::api::NavMode::All, 0, 16),
        JobResult::into_frames_window,
    );
    assert_ne!(window.items.len(), 0);
    t.select_video(id, video).expect("piste choisie");
    let req = ma_engine::api::FrameRequest {
        video,
        pres_idx: 0,
        region: None,
        out_width: 160,
        out_height: 90,
    };
    assert!(matches!(
        t.request_frame(id, req),
        Err(ApiError::Unsupported {
            reason: ma_engine::api::UnsupportedReason::Encrypted
        })
    ));
    assert!(t.syntax_frame(id, video, 0).is_err());
}

/// Une variante chiffrée n'aura jamais d'image décodée : ni l'analyse du transport ni le contrôle des buffers
/// n'en attendent une.
#[ma_trace::covers("BUF.PASS.01")]
#[test]
fn an_undecodable_variant_waits_for_no_picture() {
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.variants[0].key = Some(ma_testkit::hls::HlsKeySpec {
        method: "SAMPLE-AES".into(),
        keyformat: None,
    });
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_owned());
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    wait_index(&t);
    let video = t.session().file.expect("fichier").video.expect("piste");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let v = value(
            &t,
            t.timing_view(id, video, true),
            JobResult::into_timing_view,
        );
        if v.buffers == PassState::Done {
            assert_eq!(v.buffers_wait, None);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "{:?}, {:?}",
            v.buffers,
            v.buffers_wait
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let all = t.analyses(id).expect("analyses").value.analyses;
    let tr = all.iter().find(|a| a.kind == AnalysisKind::Tr101290);
    assert_eq!(tr.expect("TR 101 290").auto, Some(false));
}

/// Revue de la tâche 14 (I2, spec §3.3 bis) : ouverture d'office d'une variante en direct : elle
/// attend la 1re phase du contrôle et reprend ses segments reconstitués, sans `reconstruct`.
#[ma_trace::covers("HLS.RECON.04")]
#[test]
fn default_open_includes_reconstructed_segments() {
    let fx = HlsFixture::build(&window_spec(true));
    let server = TestServer::start(fx.dir().to_owned());
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let page = value(&t, t.segments(id, 0, 100), JobResult::into_segments);
    assert!(page.total > 3, "{} segments", page.total);
    assert!(page.rows.iter().any(|r| r.reconstructed));
}

/// Revue de la tâche 14 (I2b, Ruling 14) : `reconstruct` lancé pendant la 1re phase du contrôle
/// attend sa fin et reprend ses segments : une seule reconstitution par variante.
#[test]
fn reconstruct_during_phase_one_is_serialized() {
    let mut spec = window_spec(true);
    spec.variants.push(spec.variants[0].clone());
    spec.variants[1].resolution = Some((640, 360));
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_owned());
    // Sondages lents : la 1re phase dure.
    for v in 0..2 {
        for k in (0..4).chain(7..10) {
            server.fault(
                &fx.segment(v, k),
                Fault::Latency(Duration::from_millis(150)),
            );
        }
    }
    let t = engine_with_ffmpeg();
    let id = t
        .open_url(server.url(fx.master()).as_str())
        .expect("open_url");
    wait_ready(&t.rx, id);
    let next = t.reconstruct(id, 0).expect("reconstruct");
    wait_ready(&t.rx, next);
    wait_control(&t, next);
    let page = value(
        &t,
        t.report_page(
            next,
            ReportFilter {
                ids: vec!["hls-reconstructed".to_owned()],
                ..ReportFilter::default()
            },
            ReportFrom::Start,
            10,
        ),
        JobResult::into_report_page,
    );
    let of_v0 =
        page.rows
            .iter()
            .filter(|r| {
                r.description.params.iter().any(|(k, v)| {
                    k == "variant" && matches!(v, ma_engine::api::ParamValue::UInt(0))
                })
            })
            .count();
    assert_eq!(of_v0, 1, "{:#?}", page.rows);
}

/// Revue de la tâche 14 (M2, M1) : le détail d'un segment commence par ses paquets PAT et PMT ;
/// durée reconstituée jamais estimée.
#[test]
fn segment_detail_starts_with_pat_and_pmt() {
    let fx = HlsFixture::build(&main_spec());
    let server = serve(&fx);
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let next = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    wait_ready(&t.rx, next);
    wait_index(&t);
    let d = value(
        &t,
        t.segment_detail(next, 1),
        JobResult::into_segment_detail,
    );
    let tables: Vec<&str> = d.psi.iter().take(2).map(|p| p.table.as_str()).collect();
    assert_eq!(tables, ["PAT", "PMT"], "{:?}", d.psi);
    assert_eq!(d.psi[0].pid, 0);
    assert!(d.psi.len() <= 64);
    let summary = value(&t, t.variants(next), JobResult::into_variants);
    assert!(summary.variants.iter().all(|v| v.reconstructed_s.is_none()));
}

/// F12 : un `emsg` d'un fMP4 seul est listé avec son genre, son instant (`pts / 90 000`) et
/// l'image de l'alignement qui porte cet instant (pas celle qui contient l'octet de la boîte,
/// dernière image du fragment précédent) ; l'image le rend dans ses événements ; un `emsg` hors
/// du fichier n'a pas d'image.
#[ma_trace::covers("MP4.EVENT.01")]
#[test]
fn emsg_event_view_frame_and_kind() {
    use ma_engine::api::{EventKindName, EventSourceView};
    let t = engine_with_ffmpeg();
    let id = t.open(&ma_testkit::corpus_file("fmp4_emsg"), None);
    wait_ready(&t.rx, id);
    wait_index(&t);
    let video = t
        .engine
        .session()
        .file
        .and_then(|f| f.video)
        .expect("piste montrée");
    let page = value(
        &t,
        t.events(id, 1, 100, None, None, None),
        JobResult::into_events,
    );
    assert_eq!(page.total, 3, "{:#?}", page.rows);
    for e in &page.rows {
        assert_eq!(e.kind, EventKindName::Emsg);
        assert!(matches!(e.source, EventSourceView::Bytes { track: 0, .. }));
        assert_eq!(e.segment, None);
        // Timescale de l'événement (MP4.EVENT.01).
        assert!(e.timescale.is_some_and(|ts| ts > 0), "{e:?}");
    }
    let scte = &page.rows[0];
    assert_eq!(scte.time_s, Some(217_800.0 / 90_000.0));
    let frame = scte.frame.expect("image de l'emsg");
    let data = value(
        &t,
        t.frame_data(id, video, frame),
        JobResult::into_frame_data,
    );
    // Image 60 en présentation (2,40 s) : [2,40 s ; 2,44 s) porte 2,42 s.
    assert_eq!((data.entry.pres_idx, data.entry.time), (60, 216_000));
    let on = data.events.expect("événements de l'image");
    assert!(on.iter().any(|e| e.seq == scte.seq), "{on:#?}");
    // L'octet de l'emsg tombe avant le fragment 2 (images 50 à 74 en décodage) : jamais son image.
    assert!(frame >= 50, "{frame}");
    let out = &page.rows[2];
    assert!(!out.placed);
    assert_eq!(out.frame, None);
    // Image voisine : sans l'événement ; non placé : sur aucune image.
    let next = value(
        &t,
        t.frame_data(id, video, frame + 1),
        JobResult::into_frame_data,
    );
    let near = next.events.unwrap_or_default();
    assert!(
        near.iter().all(|e| e.seq != scte.seq && e.seq != out.seq),
        "{near:#?}"
    );
}

/// TS ouvert par URL depuis un serveur sans lecture partielle, sans `HEAD` ou sans longueur
/// (bug du porteur, M8b Tâche 21 : la reconnaissance du manifeste lisait 16 octets par `Range`
/// et refusait la réponse entière d'un serveur qui ignore `Range` — « trop grande pour être lue
/// d'un bloc »).
#[ma_trace::covers("NET.HTTP.02")]
#[test]
fn open_url_plain_ts_from_limited_servers() {
    let fx = HlsFixture::build(&main_spec());
    let t = engine_with_ffmpeg();
    let modes: [&[Fault]; 4] = [
        &[Fault::NoRange],
        &[Fault::NoHead],
        &[Fault::NoLength],
        &[Fault::NoRange, Fault::NoHead, Fault::NoLength],
    ];
    for faults in modes {
        let server = serve(&fx);
        for f in faults {
            server.fault("/*", f.clone());
        }
        let id = t
            .open_url(server.url(&fx.segment(0, 0)).as_str())
            .expect("open_url");
        wait_ready(&t.rx, id);
        let s = value(&t, t.structure(id), JobResult::into_structure);
        assert!(
            matches!(s.root.kind, NodeKind::TransportStream { .. }),
            "{faults:?}"
        );
        // Manifeste servi de même : reconnu comme manifeste.
        let id = t
            .open_url(server.url(fx.master()).as_str())
            .expect("open_url");
        wait_ready(&t.rx, id);
        let s = value(&t, t.structure(id), JobResult::into_structure);
        assert!(
            matches!(s.root.kind, NodeKind::Manifest { .. }),
            "{faults:?}"
        );
    }
}

/// Variante 0 et rendu audio de mêmes numéros de séquence : segment 2 de la variante et segment 3
/// du rendu absents ; une 2e variante cite la même playlist que la 1re.
fn rendition_fixture() -> HlsFixture {
    let mut spec = HlsSpec::new("ts_ref", 1, 5);
    spec.audio_rendition = Some("fr".to_owned());
    let fx = HlsFixture::build(&spec);
    let list = fx.dir().join("a/index.m3u8");
    let text = std::fs::read_to_string(&list).expect("playlist du rendu");
    std::fs::write(&list, text.replace("../v0/", "")).expect("playlist du rendu");
    for k in [0, 1, 2, 4] {
        let to = fx.dir().join(format!("a/seg{k}.ts"));
        std::fs::copy(fx.dir().join(fx.segment(0, k)), to).expect("segment du rendu");
    }
    std::fs::remove_file(fx.dir().join(fx.segment(0, 2))).expect("segment de la variante");
    let master = fx.dir().join(fx.master());
    let text = std::fs::read_to_string(&master).expect("maître");
    let again = "#EXT-X-STREAM-INF:BANDWIDTH=5000000,AUDIO=\"aud\"\nv0/index.m3u8\n";
    std::fs::write(&master, text + again).expect("maître");
    fx
}

/// Segments des messages `id` du rapport, et lignes de la table en erreur.
fn placed(t: &common::TestEngine, s: SessionId, id: &str) -> (Vec<Option<u32>>, Vec<u32>) {
    let filter = ReportFilter {
        ids: vec![id.to_owned()],
        ..ReportFilter::default()
    };
    let page = value(
        t,
        t.report_page(s, filter, ReportFrom::Start, 100),
        JobResult::into_report_page,
    );
    let mut said: Vec<_> = page.rows.iter().map(|r| r.segment).collect();
    said.sort_unstable();
    let rows = value(t, t.segments(s, 0, 100), JobResult::into_segments).rows;
    let red = rows.iter().filter(|r| r.errors > 0).map(|r| r.index);
    (said, red.collect())
}

/// Un message du contrôle n'est rattaché qu'à la table de sa playlist : variante, rendu, ou
/// variante qui partage la playlist d'une autre (T-I2).
#[ma_trace::covers("RPT.POS.01", "SEG.TABLE.01")]
#[test]
fn control_messages_stay_on_their_playlist() {
    let fx = rendition_fixture();
    let server = TestServer::start(fx.dir().to_owned());
    let t = engine_with_ffmpeg();
    let mut id = open_main(&t, &server, &fx);
    wait_control(&t, id);
    for (which, line) in [(Ok(0), 2), (Ok(1), 2), (Err(0), 3)] {
        id = match which {
            Ok(v) => t.analyze_variant(id, Some(v)).expect("analyze_variant"),
            Err(r) => t.analyze_rendition(id, r).expect("analyze_rendition"),
        };
        wait_ready(&t.rx, id);
        wait_index(&t);
        assert_eq!(
            placed(&t, id, "hls-segment-unreachable"),
            (vec![None, Some(line)], vec![line]),
            "{which:?}"
        );
    }
}

/// `EXT-X-MEDIA-SEQUENCE:1` et une URI illisible au numéro 3 : le segment 6, absent, a le même
/// numéro dans les deux messages, et leur lien mène à sa ligne, même décalée par un segment
/// reconstitué après le contrôle (T-I3).
#[ma_trace::covers("RPT.POS.01", "SEG.MISSING.01")]
#[test]
fn a_missing_segment_has_one_number_and_one_row() {
    let mut spec = HlsSpec::new("ts_ref", 1, 8);
    spec.window = Some((1, 7));
    spec.removed = vec![(0, 6)];
    let fx = HlsFixture::build(&spec);
    let list = fx.dir().join(fx.media(0));
    let text = std::fs::read_to_string(&list).expect("playlist");
    let edited = text.replace("seg3.ts", "http://[");
    assert!(
        edited.contains("SEQUENCE:1") && edited.contains("http://["),
        "{edited}"
    );
    std::fs::write(&list, edited).expect("playlist");
    let server = TestServer::start(fx.dir().to_owned());
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let check = |id, want: &[u64]| {
        wait_ready(&t.rx, id);
        wait_index(&t);
        wait_control(&t, id);
        let rows = value(&t, t.segments(id, 0, 100), JobResult::into_segments).rows;
        assert_eq!(rows.iter().map(|r| r.seq).collect::<Vec<_>>(), want);
        let line = rows.iter().find(|r| r.seq == 6).map(|r| r.index);
        for msg in ["ott-segment-lost", "hls-segment-unreachable"] {
            let filter = ReportFilter {
                ids: vec![msg.to_owned()],
                ..ReportFilter::default()
            };
            let page = value(
                &t,
                t.report_page(id, filter, ReportFrom::Start, 10),
                JobResult::into_report_page,
            );
            assert_eq!(page.rows.len(), 1, "{msg}");
            let row = &page.rows[0];
            let number = row.description.params.iter().find(|p| p.0 == "number");
            assert_eq!(
                number.map(|p| &p.1),
                Some(&ma_engine::api::ParamValue::UInt(6)),
                "{msg}"
            );
            assert_eq!(row.segment, line, "{msg}");
        }
    };
    let id = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    check(id, &[1, 2, 4, 5, 6, 7]);
    let id = t.reconstruct(id, 0).expect("reconstruct");
    check(id, &[0, 1, 2, 4, 5, 6, 7]);
}

/// Playlist d'un rendu injoignable : dite dans le résumé, dans l'arbre et à l'ouverture, comme celle
/// d'une variante (z2-I2).
#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn rendition_says_why_its_playlist_is_unreachable() {
    let fx = rendition_fixture();
    let server = TestServer::start(fx.dir().to_owned());
    server.fault("a/index.m3u8", Fault::NotFound);
    let t = engine_with_ffmpeg();
    let id = open_main(&t, &server, &fx);
    let sum = value(&t, t.variants(id), JobResult::into_variants);
    assert_eq!(sum.renditions[0].error.as_deref(), Some("404"));
    let s = value(&t, t.structure(id), JobResult::into_structure);
    let node = find(&s.root, "rendition:0").expect("rendu");
    assert!(
        matches!(&node.kind, NodeKind::Rendition { error: Some(e), .. } if e == "404"),
        "{node:#?}"
    );
    let next = t.analyze_rendition(id, 0).expect("analyze_rendition");
    let deadline = Instant::now() + WAIT;
    let error = loop {
        let e =
            t.rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        if let Event::Session {
            session: Some(s),
            state: SessionState::Failed,
            error,
        } = e.expect("échec de la session")
            && s == next
        {
            break error;
        }
    };
    assert!(
        matches!(
            &error,
            Some(ApiError::Io { net: Some(n), .. }) if n.status == Some(404)
        ),
        "{error:?}"
    );
}
