//! API DASH du moteur (M8d, Tâche 13) : ouverture d'un MPD par URL ou en fichier, arbre,
//! positions des messages, segments, segments calculés, résumé par Period, contrôle partagé d'une
//! variante à l'autre. Serveur HTTP local (`TestServer`), jamais Internet ; horloge injectée.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{TestEngine, WAIT, engine_with_ffmpeg, engine_with_hooks};
use ma_dash::{DateTime, parse_datetime};
use ma_engine::api::{
    AddressingName, AnalysisKind, ApiError, ComputedPage, DashContentName, DashRepInfo, Event,
    EventSourceView, ExportFormat, FamilyName, JobResult, JobState, LineCounts, Locale,
    ManifestLineKind, ManifestPos, ManifestRef, NodeKind, OttFormatName, Reply, ReportExport,
    ReportFilter, ReportFrom, ReportPage, ReportRow, RequestField, RunState, SegmentOriginName,
    SegmentPage, SegmentPlace, SegmentTally, SegmentView, SessionId, SessionState, Structure,
    StructureNode, VariantsSummary,
};
use ma_engine::{MAX_COMPUTED_PAGE, TestHooks};
use ma_open::ott::DashClock;
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::http::{Fault, TestServer};
use ma_trace::covers;

/// Heure de publication de `dash_dynamic` : 3 segments par Period dans la fenêtre.
const LIVE: &str = "2026-01-01T00:00:20Z";

/// Horloge arrêtée.
struct Fixed(DateTime);

impl DashClock for Fixed {
    fn now(&self) -> DateTime {
        self.0
    }
}

fn fixed(at: &str) -> Arc<Fixed> {
    Arc::new(Fixed(parse_datetime(at).expect("instant")))
}

fn spec(name: &str, edits: &[(&str, &str)]) -> DashSpec {
    let mut s = DashSpec::new(name);
    s.edits = edits
        .iter()
        .map(|(from, to)| MpdEdit::Replace {
            from: (*from).to_owned(),
            to: (*to).to_owned(),
        })
        .collect();
    s
}

/// MPD servi en HTTP et moteur à l'heure [`LIVE`].
struct Env {
    // Ordre de `Drop` : le moteur, puis le serveur, puis le dossier servi.
    t: TestEngine,
    server: TestServer,
    fx: DashFixture,
}

fn env(spec: &DashSpec) -> Env {
    env_at(spec, fixed(LIVE))
}

fn env_at(spec: &DashSpec, clock: Arc<dyn DashClock>) -> Env {
    let fx = DashFixture::build(spec);
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let t = engine_with_hooks(TestHooks {
        dash_clock: Some(clock),
        ..TestHooks::default()
    });
    Env { t, server, fx }
}

fn corpus(name: &str) -> Env {
    env(&DashSpec::new(name))
}

impl Env {
    /// Session ouverte sur le MPD, pas attendue.
    fn start(&self) -> SessionId {
        let url = self.fx.url(&self.server);
        self.t.open_url(url.as_str()).expect("open_url")
    }

    fn open(&self) -> SessionId {
        let id = self.start();
        self.ready(id);
        id
    }

    fn ready(&self, id: SessionId) {
        if let Err(e) = self.settled(id) {
            panic!("échec : {e:?}");
        }
    }

    /// Attend `Ready` ou l'erreur de `Failed`.
    fn settled(&self, id: SessionId) -> Result<(), Option<ApiError>> {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let e = self.t.rx.recv_timeout(left).expect("session jamais prête");
            if let Event::Session {
                session: Some(s),
                state,
                error,
            } = e
                && s == id
            {
                match state {
                    SessionState::Ready => return Ok(()),
                    SessionState::Failed => return Err(error),
                    _ => {}
                }
            }
        }
    }

    fn analyze(&self, from: SessionId, variant: u32) -> SessionId {
        let id = self
            .t
            .analyze_variant(from, Some(variant))
            .expect("analyze_variant");
        self.ready(id);
        id
    }

    fn value<T>(&self, reply: Result<Reply<T>, ApiError>, into: fn(JobResult) -> Option<T>) -> T {
        match reply.expect("réponse") {
            Reply::Ready { value, .. } => value,
            Reply::Deferred { session, job } => {
                let deadline = Instant::now() + WAIT;
                loop {
                    match self.t.job_result(session, job) {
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

    fn structure(&self, id: SessionId) -> Structure {
        self.value(self.t.structure(id), JobResult::into_structure)
    }

    fn variants(&self, id: SessionId) -> VariantsSummary {
        self.value(self.t.variants(id), JobResult::into_variants)
    }

    fn segments(&self, id: SessionId) -> SegmentPage {
        self.value(self.t.segments(id, 0, 500), JobResult::into_segments)
    }

    fn report(&self, id: SessionId, filter: ReportFilter) -> ReportPage {
        let page = self.t.report_page(id, filter, ReportFrom::Start, 500);
        self.value(page, JobResult::into_report_page)
    }

    fn with_id(&self, id: SessionId, msg: &str) -> ReportPage {
        self.report(
            id,
            ReportFilter {
                ids: vec![msg.to_owned()],
                ..ReportFilter::default()
            },
        )
    }

    fn computed(&self, id: SessionId, variant: u32, from: u32, count: u32) -> ComputedPage {
        let page = self.t.computed_segments(id, variant, None, from, count);
        self.value(page, |_| None)
    }

    /// Attend la fin du contrôle, et que le rapport ait reçu tous ses messages (écrits par un autre
    /// fil) : autant que ceux que compte la marge du MPD.
    fn control(&self, id: SessionId) {
        let state = Env::until("contrôle", || {
            let all = self.t.analyses(id).ok()?.value.analyses;
            let run = all.into_iter().find(|a| a.kind == AnalysisKind::Manifest)?;
            let state = run.current?.state;
            (state != RunState::Running).then_some(state)
        });
        assert_eq!(state, RunState::Complete);
        let margin = self.t.manifest_text(id, ManifestRef::Master, false);
        let margin = self.value(margin, JobResult::into_manifest_text);
        let said: u32 = margin
            .lines
            .iter()
            .map(|l| l.errors + l.warnings + l.infos)
            .sum();
        Env::until("messages du contrôle", || {
            let rows = self.report(id, ReportFilter::default()).rows;
            let located = rows.iter().filter(|r| r.manifest.is_some()).count();
            (located >= said as usize).then_some(())
        });
    }

    /// Attend la fin de l'indexation de la session courante.
    fn index(&self) {
        Env::until("indexation", || {
            let f = self.t.session().file?;
            f.index.complete.then_some(())
        });
    }

    fn until<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(v) = ready() {
                return v;
            }
            assert!(Instant::now() < deadline, "{what} : jamais fini");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Requêtes reçues pour `path`, toutes méthodes.
    fn count(&self, path: &str) -> usize {
        let all = self.server.requests();
        all.iter().filter(|(_, p, _)| p == path).count()
    }

    /// Texte du MPD servi.
    fn mpd(&self) -> String {
        std::fs::read_to_string(&self.fx.mpd).expect("MPD")
    }

    /// Ligne (à partir de 1) de la `nth` occurrence de `needle` dans le MPD.
    fn line(&self, needle: &str, nth: usize) -> u32 {
        let mpd = self.mpd();
        let mut lines = mpd.lines().enumerate().filter(|(_, l)| l.contains(needle));
        let (i, _) = lines.nth(nth).expect("ligne");
        u32::try_from(i + 1).expect("ligne")
    }
}

fn master(line: u32, path: &str) -> ManifestPos {
    ManifestPos {
        playlist: ManifestRef::Master,
        line,
        path: Some(path.to_owned()),
    }
}

fn ids(nodes: &[StructureNode]) -> Vec<&str> {
    nodes.iter().map(|n| n.id.as_str()).collect()
}

fn find<'a>(n: &'a StructureNode, id: &str) -> &'a StructureNode {
    fn walk<'a>(n: &'a StructureNode, id: &str) -> Option<&'a StructureNode> {
        if n.id == id {
            return Some(n);
        }
        n.children.iter().find_map(|c| walk(c, id))
    }
    walk(n, id).unwrap_or_else(|| panic!("nœud {id} absent"))
}

fn rep_info(n: &StructureNode) -> &DashRepInfo {
    match &n.kind {
        NodeKind::Variant { dash, .. } | NodeKind::Rendition { dash, .. } => {
            dash.as_ref().expect("Representation")
        }
        k => panic!("nature {k:?}"),
    }
}

/// 1er segment de la variante 0 absent, dont la Representation s'appelle `v720`.
fn v720() -> DashSpec {
    let mut s = spec(
        "dash_template_number",
        &[
            (r#"<Representation id="0""#, r#"<Representation id="v720""#),
            ("init-$RepresentationID$.m4s", "init-0.m4s"),
            ("seg-$RepresentationID$-", "seg-0-"),
            (r#"minBufferTime="PT4.0S""#, r#"minBufferTime="oups""#),
        ],
    );
    s.removed = vec![("v720".to_owned(), 3)];
    s
}

// ------------------------------------------------------------------ positions

#[covers("RPT.POS.02")]
#[test]
fn report_row_has_path() {
    let e = {
        // Le segment retiré se nomme d'après le MPD d'origine.
        let mut s = v720();
        s.removed = vec![("0".to_owned(), 3)];
        env(&s)
    };
    let id = e.open();
    e.control(id);
    let page = e.with_id(id, "dash-segment-unreachable");
    let rows = page.rows;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let path = "Period[0]/AdaptationSet[0]/Representation[v720]";
    let pos = master(e.line("v720", 0), path);
    assert_eq!(rows[0].manifest.as_ref(), Some(&pos));
    assert_eq!(rows[0].family, FamilyName::Dash);
    // Attribut de la racine : la ligne est celle de l'élément.
    let page = e.with_id(id, "dash-malformed-attribute");
    let root = e.line("<MPD", 0);
    assert_eq!(
        page.rows[0].manifest,
        Some(master(root, "MPD@minBufferTime"))
    );
    // Filtre par ligne : l'élément n'y change rien.
    let on_line = |path: Option<String>| {
        e.report(
            id,
            ReportFilter {
                manifest: Some(ManifestPos {
                    path,
                    ..pos.clone()
                }),
                ..ReportFilter::default()
            },
        )
    };
    let all = on_line(None);
    assert!(all.rows.iter().any(|r| r.seq == rows[0].seq));
    assert_eq!(on_line(pos.path.clone()).total, all.total);
    // Message sans élément précis : la racine.
    let e = corpus("dash_dynamic");
    let id = e.open();
    e.control(id);
    let page = e.with_id(id, "dash-live-mpd");
    assert_eq!(
        page.rows[0].manifest,
        Some(master(e.line("<MPD", 0), "MPD"))
    );
}

/// Texte du MPD : chaque ligne dit son élément et la fin de son bloc, ses messages, et aucune
/// ligne n'est insérée pour un segment reconstitué.
#[covers("RPT.POS.02", "DASH.RECON.01")]
#[test]
fn manifest_text_has_paths_and_folds() {
    let e = corpus("dash_dynamic");
    let id = e.open();
    e.control(id);
    let v0 = e.analyze(id, 0);
    let text = e.value(
        e.t.manifest_text(v0, ManifestRef::Master, false),
        JobResult::into_manifest_text,
    );
    let mpd = e.mpd();
    let got: Vec<&str> = text.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(got, mpd.lines().collect::<Vec<_>>());
    let line = |needle: &str, nth| &text.lines[e.line(needle, nth) as usize - 1];
    let period = line("<Period", 1);
    assert_eq!(period.path.as_deref(), Some("Period[1]"));
    assert_eq!(period.fold_end, Some(e.line("</Period>", 1)));
    let rep = line("<Representation", 0);
    let path = "Period[0]/AdaptationSet[0]/Representation[0]";
    assert_eq!(rep.path.as_deref(), Some(path));
    let timeline = line("<SegmentTimeline>", 0);
    assert_eq!(timeline.fold_end, Some(e.line("</SegmentTimeline>", 0)));
    // Élément d'une seule ligne : rien à replier ; fin de bloc : aucun élément.
    let event = line("<Event ", 0);
    assert!(event.path.is_some() && event.fold_end.is_none());
    assert_eq!(line("</Period>", 0).path, None);
    assert!(
        text.lines
            .iter()
            .all(|l| matches!(l.kind, ManifestLineKind::Original { .. }))
    );
    // Ses messages : ceux du rapport du manifeste à cette ligne.
    let rows = e.report(id_of(&e), ReportFilter::default()).rows;
    let listed: u32 = text
        .lines
        .iter()
        .map(|l| l.errors + l.warnings + l.infos)
        .sum();
    let located = rows.iter().filter(|r| r.manifest.is_some()).count();
    assert!(located > 0 && listed as usize >= located);
}

/// MPD sur une seule ligne : le renvoi du rapport a besoin de la place de chaque élément dans la
/// ligne (rang UTF-16, un caractère hors du plan de base avant eux).
#[covers("RPT.POS.02", "UI.DASH.MANIFEST.01")]
#[test]
fn elements_of_a_shared_line_have_their_column() {
    let e = corpus("dash_multiperiod");
    let one_line = e
        .mpd()
        .replace(['\n', '\t'], " ")
        .replacen("<Period", "<!-- é 𝄞 --><Period", 1);
    std::fs::write(&e.fx.mpd, &one_line).expect("MPD");
    let id = e.open();
    let read = |id| {
        e.value(
            e.t.manifest_text(id, ManifestRef::Master, false),
            JobResult::into_manifest_text,
        )
    };
    let text = read(id);
    assert_eq!(text.lines.len(), 1);
    assert_eq!(text.lines[0].text, one_line);
    let units: Vec<u16> = one_line.encode_utf16().collect();
    let at = |path: &str| {
        let all = text.lines[0].elements.as_deref().unwrap_or_default();
        let el = all.iter().find(|x| x.path == path);
        let from = el.unwrap_or_else(|| panic!("{path} absent")).column as usize;
        String::from_utf16(&units[from..]).expect("UTF-16")
    };
    assert!(at("MPD").starts_with("<MPD "));
    assert!(at("Period[0]").starts_with("<Period "));
    let second = at("Period[1]");
    assert!(second.starts_with("<Period ") && !second[1..].contains("<Period "));
    let rep = at("Period[1]/AdaptationSet[0]/Representation[p1-0]");
    assert!(rep.starts_with("<Representation id=\"p1-0\"") && second.ends_with(&rep));
    // Une ligne par élément : `path` suffit.
    let e = corpus("dash_multiperiod");
    let id = e.open();
    let text = e.value(
        e.t.manifest_text(id, ManifestRef::Master, false),
        JobResult::into_manifest_text,
    );
    let shared = text.lines.iter().filter(|l| l.elements.is_some()).count();
    assert_eq!(shared, 0);
}

/// Session courante.
fn id_of(e: &Env) -> SessionId {
    e.t.session().session.expect("session")
}

// ------------------------------------------------------------------ arbre

#[covers("DASH.PERIOD.01", "DASH.SEG.04")]
#[test]
fn tree_periods_sets_reps() {
    let e = corpus("dash_multiperiod");
    let id = e.open();
    e.control(id);
    e.index();
    let root = e.structure(id).root;
    assert!(
        matches!(
            root.kind,
            NodeKind::Manifest {
                format: OttFormatName::Dash,
                live: false,
                periods: Some(2),
                ..
            }
        ),
        "{:?}",
        root.kind
    );
    assert_eq!(ids(&root.children), ["period:0", "period:1"]);
    let period = &root.children[1];
    assert_eq!(
        period.kind,
        NodeKind::Period {
            period: 1,
            id: Some("1".to_owned()),
            start_s: 12.0,
            duration_s: Some(10.0),
        }
    );
    assert_eq!(ids(&period.children), ["aset:1:0", "aset:1:1"]);
    let set = &period.children[0];
    assert_eq!(
        set.kind,
        NodeKind::AdaptationSet {
            period: 1,
            aset: 0,
            content: DashContentName::Video,
            // Codec de cette Period, pas celui du 1er init.
            codecs: Some("hvc1".to_owned()),
            addressing: Some(AddressingName::TemplateNumber),
            lang: None,
            protected: false,
        }
    );
    assert_eq!(ids(&set.children), ["variant:1"]);
    assert_eq!(ids(&period.children[1].children), ["rendition:1"]);
    let info = rep_info(&set.children[0]);
    assert_eq!(
        *info,
        DashRepInfo {
            period: 1,
            aset: 0,
            rep_id: "p1-0".to_owned(),
            segments: Some(5),
            origin: SegmentOriginName::Computed,
            index_pending: false,
            index_failed: false,
            bandwidth: Some(1_067_384),
            protected: false,
        }
    );
    // Aucun nœud de segment ; la variante analysée porte ses pistes.
    let first = find(&root, "variant:0");
    assert!(matches!(
        first.kind,
        NodeKind::Variant { analyzed: true, .. }
    ));
    assert!(
        first
            .children
            .iter()
            .all(|n| matches!(n.kind, NodeKind::InitSegment { .. })),
        "{first:#?}"
    );
}

/// `EventStream` d'une Period, texte et images : dans l'arbre ; compteurs d'une Period et d'un
/// `AdaptationSet` : les messages situés sous eux.
#[covers("DASH.PERIOD.01", "DASH.EVENT.01")]
#[test]
fn tree_counts_by_path() {
    let mut s = DashSpec::new("dash_dynamic");
    s.edits = vec![MpdEdit::InsertAfter {
        anchor: "</EventStream>".to_owned(),
        xml: r#"<AdaptationSet contentType="text" mimeType="application/ttml+xml" lang="fr"><Representation id="sub/1" bandwidth="1"><BaseURL>absent.ttml</BaseURL></Representation></AdaptationSet>"#.to_owned(),
    }];
    let e = env(&s);
    let id = e.open();
    e.control(id);
    let root = e.structure(id).root;
    let p0 = find(&root, "period:0");
    let stream = find(p0, "events:0:0");
    assert_eq!(
        stream.kind,
        NodeKind::EventStream {
            period: 0,
            stream: 0,
            scheme: Some("urn:scte:scte35:2013:xml".to_owned()),
            events: 2,
        }
    );
    let text = find(p0, "rep:0:0:0");
    assert_eq!(
        text.kind,
        NodeKind::DashRepresentation {
            period: 0,
            aset: 0,
            rep_id: "sub/1".to_owned(),
            bandwidth: Some(1),
            codecs: None,
        }
    );
    let NodeKind::AdaptationSet { content, lang, .. } = &find(p0, "aset:0:0").kind else {
        panic!("ensemble");
    };
    assert_eq!(
        (*content, lang.as_deref()),
        (DashContentName::Text, Some("fr"))
    );
    // Comptes égaux à ceux du rapport, par chemin.
    let rows = e.report(id, ReportFilter::default()).rows;
    let errors = |prefix: &str| {
        let under = |p: &str| p == prefix || p.starts_with(&format!("{prefix}/"));
        rows.iter()
            .filter(|r| r.severity == ma_engine::api::Severity::Error)
            .filter(|r| {
                r.manifest
                    .as_ref()
                    .and_then(|m| m.path.as_deref())
                    .is_some_and(under)
            })
            .count() as u64
    };
    assert_eq!(text.errors, 1, "{rows:#?}");
    for (node, path) in [
        ("period:0", "Period[0]"),
        ("period:1", "Period[1]"),
        ("aset:0:0", "Period[0]/AdaptationSet[0]"),
        ("rep:0:0:0", "Period[0]/AdaptationSet[0]/Representation[0]"),
    ] {
        assert_eq!(find(&root, node).errors, errors(path), "{node}");
    }
}

/// Index d'un `SegmentBase` : « segments à lire » tant qu'il n'est pas lu, puis son compte ;
/// illisible, il ne reste pas « à lire ».
#[covers("DASH.SEG.04")]
#[test]
fn index_pending_until_read() {
    let e = env(&spec(
        "dash_single_file",
        &[(r#"indexRange="732-855""#, r#"indexRange="0-100""#)],
    ));
    for f in 0..3 {
        e.server
            .fault(&format!("/manifest-stream{f}.mp4"), Fault::Hold);
    }
    let id = e.open();
    let all = ["variant:0", "variant:1", "rendition:0"];
    let root = e.structure(id).root;
    for node in all {
        let info = rep_info(find(&root, node));
        assert!(info.index_pending, "{node}");
        assert_eq!(
            (info.segments, info.origin),
            (None, SegmentOriginName::Listed)
        );
    }
    let sum = e.variants(id);
    assert!(sum.variants[0].dash.as_ref().expect("dash").index_pending);
    for f in 0..3 {
        e.server.clear_faults(&format!("/manifest-stream{f}.mp4"));
    }
    e.control(id);
    let root = e.structure(id).root;
    let got: Vec<_> = all
        .iter()
        .map(|n| {
            let i = rep_info(find(&root, n));
            (i.index_pending, i.segments)
        })
        .collect();
    assert_eq!(got, [(false, Some(6)), (false, Some(6)), (false, None)]);
    let sum = e.variants(id);
    assert_eq!(sum.variants[1].segments, 6);
    assert!((sum.variants[1].listed_s - 12.0).abs() < 1e-6);
}

/// Ce que l'arbre (« à lire », segments, durée listée) et le résumé (segments, durée listée) disent
/// de la variante 0.
type Listed = ((bool, Option<u32>, Option<f64>), (u32, f64));

fn listed(e: &Env, id: SessionId) -> Listed {
    let root = e.structure(id).root;
    let n = find(&root, "variant:0");
    let NodeKind::Variant { listed_s, .. } = &n.kind else {
        panic!("nature {:?}", n.kind);
    };
    let info = rep_info(n);
    let v = e.variants(id).variants.swap_remove(0);
    assert_eq!(v.dash.as_ref(), Some(info));
    (
        (info.index_pending, info.segments, *listed_s),
        (v.segments, v.listed_s),
    )
}

/// `dash_single_file` dont la 1re vidéo n'a aucun `SegmentBase`, retouché ensuite par `edits`.
fn base_url_alone(edits: &[(&str, &str)]) -> Env {
    let base = "<SegmentBase indexRange=\"801-912\">\n\t\t\t\t\t<Initialization range=\"0-800\" />\n\t\t\t\t</SegmentBase>";
    let all: Vec<_> = [(base, "")].iter().chain(edits).copied().collect();
    env(&spec("dash_single_file", &all))
}

/// `dash_single_file`, fichiers retenus : aucun index n'est lu.
fn hold_files(e: &Env) {
    for f in 0..3 {
        e.server
            .fault(&format!("/manifest-stream{f}.mp4"), Fault::Hold);
    }
}

/// `BaseURL` seule : le fichier entier est le segment, aucun index n'est à lire.
#[covers("DASH.SEG.04")]
#[test]
fn base_url_alone_is_one_segment_at_opening() {
    let e = base_url_alone(&[]);
    hold_files(&e);
    let id = e.open();
    assert_eq!(listed(&e, id), ((false, Some(1), Some(12.0)), (1, 12.0)));
}

#[covers("DASH.SEG.04")]
#[test]
fn base_url_alone_is_one_segment_after_the_control() {
    let e = base_url_alone(&[]);
    let id = e.open();
    e.control(id);
    assert_eq!(listed(&e, id), ((false, Some(1), Some(12.0)), (1, 12.0)));
}

/// Ni `SegmentBase` ni `BaseURL` : l'adresse serait celle du MPD, aucun segment.
#[covers("DASH.SEG.04")]
#[test]
fn no_address_has_no_segment_and_nothing_to_read() {
    let e = base_url_alone(&[("<BaseURL>manifest-stream0.mp4</BaseURL>", "")]);
    let id = e.open();
    assert_eq!(listed(&e, id), ((false, None, None), (0, 0.0)));
}

#[covers("DASH.SEG.04")]
#[test]
fn index_to_read_has_no_listed_duration() {
    let e = corpus("dash_single_file");
    hold_files(&e);
    let id = e.open();
    assert_eq!(listed(&e, id), ((true, None, None), (0, 0.0)));
}

#[covers("DASH.SEG.04")]
#[test]
fn invalid_index_has_no_listed_duration() {
    let e = env(&spec("dash_single_file", &[("801-912", "0-100")]));
    let id = e.open();
    e.control(id);
    assert_eq!(listed(&e, id), ((false, None, None), (0, 0.0)));
}

/// Index de 12 s dans une Period de 16 s : la durée est celle des segments.
#[covers("DASH.SEG.04")]
#[test]
fn index_shorter_than_its_period_lists_its_own_duration() {
    let e = env(&spec("dash_single_file", &[("PT12.0S", "PT16.0S")]));
    let id = e.open();
    e.control(id);
    assert_eq!(listed(&e, id), ((false, Some(6), Some(12.0)), (6, 12.0)));
}

/// Index de 12 s dans une Period de 7 s : 4 segments de 2 s, le dernier coupé à la fin de la Period.
#[covers("DASH.SEG.04")]
#[test]
fn index_longer_than_its_period_lists_the_kept_segments() {
    let e = env(&spec("dash_single_file", &[("PT12.0S", "PT7.0S")]));
    let id = e.open();
    e.control(id);
    assert_eq!(listed(&e, id), ((false, Some(4), Some(7.0)), (4, 7.0)));
}

// ------------------------------------------------------------------ ouverture

#[covers("DASH.VAR.04")]
#[test]
fn auto_or_choice() {
    let e = corpus("dash_multiperiod");
    let id = e.open();
    let sum = e.variants(id);
    assert_eq!(
        sum.variants.iter().map(|v| v.analyzed).collect::<Vec<_>>(),
        [true, false]
    );
    assert!(e.segments(id).total > 0);
    let e = corpus("dash_dynamic");
    let id = e.open();
    let sum = e.variants(id);
    assert_eq!(sum.variants.len(), 6);
    assert!(sum.variants.iter().all(|v| !v.analyzed));
    assert!(e.t.segments(id, 0, 10).is_err());
}

#[covers("DASH.CHECK.12")]
#[test]
fn change_rep_no_new_request() {
    let e = corpus("dash_template_number");
    let id = e.open();
    e.control(id);
    let progress = |id| {
        let all = e.t.analyses(id).expect("analyses").value.analyses;
        let run = all.into_iter().find(|a| a.kind == AnalysisKind::Manifest);
        run.expect("contrôle").current.expect("analyse").state
    };
    let probes = |rep: &str| e.count(&format!("/seg-{rep}-6.m4s"));
    let before = (probes("1"), probes("2"));
    let v0 = e.analyze(id, 0);
    assert_eq!(progress(v0), RunState::Complete);
    let v1 = e.analyze(v0, 1);
    assert_eq!(progress(v1), RunState::Complete);
    e.index();
    assert_eq!(e.count("/manifest.mpd"), 1);
    // Rien de sondé à nouveau par un contrôle : le rendu n'est plus demandé.
    assert_eq!(probes("2"), before.1);
    let v = &e.variants(v1).variants[1];
    assert!(v.analyzed);
    // Les messages du contrôle suivent, une fois chacun.
    let rows = e.report(v1, ReportFilter::default()).rows;
    let measured = rows
        .iter()
        .filter(|r| r.description.id == "dash-bandwidth-measured");
    assert_eq!(measured.count(), 3, "{rows:#?}");
}

#[covers("DASH.LIVE.01", "DASH.OPEN.01")]
#[test]
fn single_mpd_request_per_session() {
    // Au-delà de la tête lue pour reconnaître un format (1 Mio).
    let mut s = DashSpec::new("dash_dynamic");
    s.edits = vec![MpdEdit::InsertAfter {
        anchor: "</ProgramInformation>".to_owned(),
        xml: format!("<!--{}-->", " ".repeat(3 << 19)),
    }];
    for s in [DashSpec::new("dash_dynamic"), s] {
        let e = env(&s);
        let id = e.open();
        e.control(id);
        let v = e.analyze(id, 0);
        e.index();
        let _ = e.segments(v);
        assert_eq!(e.count("/manifest.mpd"), 1);
    }
}

/// Horloge qui note le fil de chaque lecture et avance d'une heure après la 1re.
struct Moving(Mutex<Vec<String>>);

impl DashClock for Moving {
    fn now(&self) -> DateTime {
        let mut reads = self.0.lock().expect("lectures");
        let thread = std::thread::current();
        reads.push(thread.name().unwrap_or_default().to_owned());
        let at = if reads.len() == 1 {
            LIVE
        } else {
            "2026-01-01T01:00:20Z"
        };
        parse_datetime(at).expect("instant")
    }
}

/// L'heure de la fenêtre est celle de l'ouverture du MPD : lue par le fil de la session, avant que
/// le contrôle existe, et la même pour lui, l'arbre et la variante ouverte.
#[covers("DASH.LIVE.01")]
#[test]
fn live_time_fixed_at_opening() {
    let clock = Arc::new(Moving(Mutex::default()));
    let e = env_at(&live_number(), clock.clone());
    let id = e.open();
    let reads = clock.0.lock().expect("lectures").clone();
    assert_eq!(reads.first().map(String::as_str), Some("ma-session"));
    e.control(id);
    let numbers = |p: &ComputedPage| p.rows.iter().map(|r| r.number).collect::<Vec<_>>();
    assert_eq!(numbers(&e.computed(id, 0, 0, 100)), [Some(9), Some(10)]);
    let v0 = e.analyze(id, 0);
    let rows = e.segments(v0).rows;
    let listed = rows.iter().filter(|r| !r.reconstructed);
    assert_eq!(
        listed.map(|r| r.number).collect::<Vec<_>>(),
        [Some(9), Some(10)]
    );
}

/// `dash_template_number` en direct : 6 segments de 2 s sur le serveur, fenêtre de 4 s.
fn live_number() -> DashSpec {
    spec(
        "dash_template_number",
        &[
            (
                r#"type="static""#,
                r#"type="dynamic" availabilityStartTime="2026-01-01T00:00:00Z" timeShiftBufferDepth="PT4S""#,
            ),
            (r#"mediaPresentationDuration="PT12.0S""#, ""),
        ],
    )
}

/// MPD refusé : l'erreur dit pourquoi ; une ressource quelconque reste « non reconnue ».
#[covers("DASH.PARSE.01")]
#[test]
fn refused_mpd_says_why() {
    let e = env(&spec("dash_template_number", &[("</MPD>", "</MPX>")]));
    let id = e.start();
    let err = e.settled(id).expect_err("MPD mal formé").expect("erreur");
    let ApiError::Manifest { message } = &err else {
        panic!("{err:?}");
    };
    assert_eq!(message.id, "dash-xml-malformed");
    assert_eq!(err.message(), *message);
    // En fichier : la même cause.
    let id = e.t.open(&e.fx.mpd, None);
    assert_eq!(e.settled(id), Err(Some(err)));
    std::fs::write(e.fx.dir.path().join("page.html"), "<html></html>").expect("page");
    let id =
        e.t.open_url(e.server.url("page.html").as_str())
            .expect("url");
    assert!(matches!(
        e.settled(id),
        Err(Some(ApiError::Unsupported { .. }))
    ));
}

/// MPD local : ouvert, analysé, sans réseau.
#[covers("DASH.OPEN.01")]
#[test]
fn local_mpd_opens() {
    let fx = DashFixture::build(&DashSpec::new("dash_multiperiod"));
    let t = engine_with_ffmpeg();
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let e = Env { t, server, fx };
    let id = e.t.open(&e.fx.mpd, None);
    e.ready(id);
    e.control(id);
    assert_eq!(e.segments(id).total, 11);
    let rows = e.report(id, ReportFilter::default()).rows;
    assert!(
        rows.iter()
            .all(|r| r.severity != ma_engine::api::Severity::Error),
        "{rows:#?}"
    );
    assert_eq!(e.server.requests(), []);
}

/// Fermée pendant la lecture du MPD : abandonnée en moins de 500 ms.
#[covers("NET.CANCEL.01")]
#[test]
fn close_while_reading_the_mpd() {
    let e = corpus("dash_template_number");
    e.server.fault("/manifest.mpd", Fault::Hold);
    let id = e.start();
    Env::until("requête", || (e.count("/manifest.mpd") == 1).then_some(()));
    let t0 = Instant::now();
    e.t.close(id).expect("fermeture");
    assert!(t0.elapsed() < Duration::from_millis(500));
}

/// Serveur sans `Range` : le fichier d'une Representation n'est envoyé qu'une fois, contrôle et
/// ouverture compris ; les constats de l'index, une fois au rapport.
#[covers("DASH.SEG.04", "DASH.SEG.06")]
#[test]
fn whole_file_sent_once_per_session() {
    let e = corpus("dash_single_file");
    let file = "/manifest-stream0.mp4";
    e.server.fault(file, Fault::NoRange);
    let id = e.open();
    let v0 = e.analyze(id, 0);
    e.control(v0);
    e.index();
    let gets = |m: &str| {
        let all = e.server.requests();
        all.iter().filter(|(x, p, _)| x == m && p == file).count()
    };
    assert_eq!(gets("GET"), 1, "{:?}", e.server.requests());
}

/// Index illisible : dit une fois par session, que le contrôle ou l'ouverture le trouve.
#[covers("DASH.SEG.04")]
#[test]
fn index_finding_said_once() {
    let e = env(&spec("dash_single_file", &[("801-912", "0-100")]));
    let id = e.open();
    let id = e.analyze(id, 0);
    e.control(id);
    e.index();
    let rows = e.with_id(id, "dash-index-range-invalid").rows;
    assert_eq!(rows.len(), 1, "{rows:#?}");
}

/// Le contrôle lit les inits des vidéos de toutes les Period avant ceux de l'audio. (L'effet de
/// `ControlOptions::first` est prouvé dans ma-open, `first_variant_is_read_first`.)
#[test]
fn control_reads_videos_before_audio() {
    // Plus d'inits audio que de connexions entre les deux vidéos de la suite.
    let mut s = DashSpec::new("dash_multiperiod");
    let audio = |k: u32| {
        format!(
            r#"<AdaptationSet contentType="audio" mimeType="audio/mp4" codecs="mp4a.40.2"><Representation id="x{k}" bandwidth="1000"><SegmentTemplate timescale="1" duration="2" media="x{k}-$Number$.m4s" initialization="x{k}-init.m4s"/></Representation></AdaptationSet>"#
        )
    };
    s.edits = vec![MpdEdit::Replace {
        from: "</Period>".to_owned(),
        to: (0..12).map(audio).chain(["</Period>".to_owned()]).collect(),
    }];
    let e = env(&s);
    let held = (0..12).map(|k| format!("/x{k}-init.m4s"));
    for path in held.chain(["/init-0.m4s", "/init-2.m4s", "/p1/init-0.m4s"].map(str::to_owned)) {
        e.server.fault(&path, Fault::Hold);
    }
    let _id = e.start();
    // Rien ne répond : les quatre lectures en vol sont les premières de la file, arrivées dans un ordre
    // quelconque. Les inits audio ne sont lus que par le contrôle.
    let asked = |p: &str| e.server.requests().iter().any(|(_, q, _)| q == p);
    let first = [
        "/init-0.m4s",
        "/p1/init-0.m4s",
        "/init-2.m4s",
        "/x0-init.m4s",
    ];
    Env::until("premiers inits", || {
        first.iter().all(|p| asked(p)).then_some(())
    });
    assert!(!asked("/x1-init.m4s"), "{:?}", e.server.requests());
}

// ------------------------------------------------------------------ segments

/// 1 800 segments de 2 s dans une timeline.
fn long_timeline() -> DashSpec {
    spec(
        "dash_template_time",
        &[
            (
                r#"mediaPresentationDuration="PT12.0S""#,
                r#"mediaPresentationDuration="PT3600S""#,
            ),
            (
                r#"<S t="0" d="25600" r="5" />"#,
                r#"<S t="0" d="25600" r="1799" />"#,
            ),
        ],
    )
}

#[covers("DASH.SEG.02")]
#[test]
fn computed_pages() {
    let e = env(&long_timeline());
    let id = e.open();
    let page = e.computed(id, 0, 0, MAX_COMPUTED_PAGE);
    assert_eq!((page.total, page.capped), (1800, false));
    assert_eq!(page.anchor_line, e.line("<SegmentTimeline>", 0));
    assert_eq!(page.rows.len(), 100);
    let last = e.computed(id, 0, 1799, 100).rows;
    assert_eq!(last.len(), 1);
    assert_eq!((last[0].rank, last[0].time), (1799, Some(1799 * 25600)));
    assert_eq!((last[0].start_s, last[0].duration_s), (3598.0, 2.0));
    assert!(
        last[0].uri.ends_with("/seg-0-46054400.m4s"),
        "{}",
        last[0].uri
    );
    assert_eq!(e.computed(id, 0, 1800, 100).rows, []);
    assert_eq!(
        e.t.computed_segments(id, 0, None, 0, MAX_COMPUTED_PAGE + 1)
            .err(),
        Some(ApiError::InvalidRequest {
            field: RequestField::Count
        })
    );
    assert_eq!(
        e.t.computed_segments(id, 9, None, 0, 1).err(),
        Some(ApiError::InvalidRequest {
            field: RequestField::Variant
        })
    );
    // Liste ou fichier unique : rien de calculé.
    let e = corpus("dash_single_file");
    let id = e.open();
    let page = e.computed(id, 0, 0, 100);
    assert_eq!((page.total, page.rows.len()), (0, 0));
}

/// Balise ouvrante sur plusieurs lignes : le bloc vient après sa fin, jamais au milieu.
#[covers("DASH.SEG.02", "UI.DASH.MANIFEST.01")]
#[test]
fn computed_anchor_follows_the_whole_start_tag() {
    let e = env(&spec(
        "dash_template_time",
        &[(
            "<SegmentTimeline>",
            "<SegmentTimeline\nxmlns:x=\"urn:demo:a>b\"\n  >",
        )],
    ));
    let id = e.open();
    let page = e.computed(id, 0, 0, 1);
    assert_eq!(page.anchor_line, e.line("<SegmentTimeline", 0) + 2);
    // Sans `SegmentTimeline` : l'élément de segment.
    let e = env(&spec(
        "dash_template_number",
        &[("<SegmentTemplate ", "<SegmentTemplate\n\n ")],
    ));
    let id = e.open();
    let page = e.computed(id, 0, 0, 1);
    assert_eq!(page.anchor_line, e.line("<SegmentTemplate", 0) + 2);
}

/// Representation audio : un rendu du manifeste, mêmes pages et mêmes bornes qu'une variante.
#[covers("DASH.SEG.02", "UI.DASH.MANIFEST.01")]
#[test]
fn computed_segments_of_a_rendition() {
    let e = corpus("dash_template_time");
    let id = e.open();
    let of = |rendition, from, count| e.t.computed_segments(id, 0, Some(rendition), from, count);
    let page = e.value(of(0, 0, 100), JobResult::into_computed_segments);
    assert_eq!(page.anchor_line, e.line("<SegmentTimeline>", 2));
    assert!(
        page.rows[0].uri.ends_with("/seg-2-0.m4s"),
        "{:?}",
        page.rows[0]
    );
    let segments = rep_info(find(&e.structure(id).root, "rendition:0")).segments;
    assert_eq!(Some(page.total), segments);
    let last = e.value(
        of(0, page.total - 1, 100),
        JobResult::into_computed_segments,
    );
    assert_eq!(last.rows.len(), 1);
    let refused = |field| Some(ApiError::InvalidRequest { field });
    assert_eq!(of(9, 0, 1).err(), refused(RequestField::Rendition));
    assert_eq!(of(0, 0, 101).err(), refused(RequestField::Count));
}

/// Les compteurs seuls : ceux de la marge du texte, les lignes sans message absentes.
#[covers("UI.DASH.MANIFEST.01", "RPT.POS.02")]
#[test]
fn manifest_counts_are_those_of_the_text() {
    let mut s = v720();
    s.removed = vec![("0".to_owned(), 3)];
    let e = env(&s);
    let id = e.open();
    e.control(id);
    let text = e.t.manifest_text(id, ManifestRef::Master, false);
    let text = e.value(text, JobResult::into_manifest_text);
    let wanted: Vec<LineCounts> = (1u32..)
        .zip(&text.lines)
        .filter(|(_, l)| l.errors + l.warnings + l.infos > 0)
        .map(|(line, l)| LineCounts {
            line,
            errors: l.errors,
            warnings: l.warnings,
            infos: l.infos,
        })
        .collect();
    assert!(wanted.len() > 1);
    let got = e.t.manifest_counts(id, ManifestRef::Master);
    let got = e.value(got, JobResult::into_manifest_counts);
    assert_eq!(got.lines, wanted);
    let absent = ManifestRef::Variant { variant: 99 };
    assert_eq!(
        e.t.manifest_counts(id, absent).err(),
        e.t.manifest_text(id, absent, false).err()
    );
}

/// Direct à durée fixe : les segments de la fenêtre à l'heure de l'ouverture ; Period suivante :
/// instants dans la présentation.
#[covers("DASH.LIVE.01", "DASH.SEG.02")]
#[test]
fn computed_segments_follow_window_and_period() {
    let e = env(&live_number());
    let id = e.open();
    let page = e.computed(id, 0, 0, 100);
    let numbers: Vec<_> = page.rows.iter().map(|r| r.number).collect();
    assert_eq!(numbers, [Some(9), Some(10)]);
    let v = &e.variants(id).variants[0];
    // Pas un total de la Period : ceux de la fenêtre.
    assert_eq!((v.segments, v.listed_s), (2, 4.0));
    let e = corpus("dash_multiperiod");
    let id = e.open();
    let row = &e.computed(id, 1, 1, 1).rows[0];
    assert_eq!((row.start_s, row.number), (14.0, Some(2)));
}

type Place = (Option<u32>, Option<u64>, Option<u64>);

fn place(s: &SegmentView) -> Place {
    (s.period, s.number, s.time)
}

#[covers("SEG.TABLE.01")]
#[test]
fn segment_view_origin_period() {
    let e = corpus("dash_template_time");
    let id = e.open();
    let id = e.analyze(id, 0);
    let rows = e.segments(id).rows;
    assert_eq!(rows.len(), 6);
    for (k, r) in (0u64..).zip(&rows) {
        assert_eq!(r.origin, Some(SegmentOriginName::Computed));
        assert_eq!(place(r), (Some(0), Some(k + 1), Some(k * 25_600)));
    }
}

/// Reconstitution demandée sur un MPD statique : rien à chercher, et aucun message d'une playlist.
#[covers("DASH.RECON.01")]
#[test]
fn reconstruct_on_demand_says_nothing_of_hls() {
    let e = corpus("dash_template_number");
    let id = e.open();
    e.control(id);
    let v0 = e.t.reconstruct(id, 0).expect("reconstruct");
    e.ready(v0);
    e.control(v0);
    assert!(e.segments(v0).rows.iter().all(|r| !r.reconstructed));
    let rows = e.report(v0, ReportFilter::default()).rows;
    let foreign =
        |r: &&ReportRow| r.family == FamilyName::Hls || r.description.id.starts_with("hls-");
    assert_eq!(rows.iter().filter(foreign).count(), 0, "{rows:#?}");
}

/// 1re image des segments d'une Representation, à travers une Period, un segment absent et un fichier
/// unique indexé (z5-I1).
#[covers("SEG.TABLE.01")]
#[test]
fn segments_first_frame_dash() {
    let first = |e: &Env| {
        let id = e.open();
        let id = e.analyze(id, 0);
        e.index();
        let rows = e.segments(id).rows;
        rows.iter().map(|r| r.first_frame).collect::<Vec<_>>()
    };
    // 50 images par segment, 6 dans la Period 0 ; 3e segment retiré.
    let e = corpus("dash_multiperiod");
    let id = e.open();
    let id = e.analyze(id, 0);
    let uri = e.segments(id).rows[2].uri.clone();
    let path = uri.split_once("127.0.0.1:").expect("URL").1;
    let path = path.split_once('/').expect("chemin").1;
    let gone = corpus("dash_multiperiod");
    std::fs::remove_file(gone.fx.dir.path().join(path)).expect("segment");
    let got = first(&gone);
    assert!(got.len() > 6, "{got:?}");
    let want = (0..)
        .filter(|&k| k != 2)
        .zip(0u32..)
        .map(|(k, n)| (k, n * 50));
    let mut all = vec![None; got.len()];
    for (k, f) in want.take_while(|w| w.0 < got.len()) {
        all[k] = Some(f);
    }
    assert_eq!(got, all);
    let got = first(&corpus("dash_single_file"));
    assert_eq!(got, (0..6).map(|k| Some(k * 50)).collect::<Vec<_>>());
}

/// Références d'un `sidx` : ni numéro ni instant, la Period seule.
#[covers("SEG.TABLE.01", "DASH.SEG.04")]
#[test]
fn indexed_segments_have_no_number() {
    let e = corpus("dash_single_file");
    let id = e.open();
    let id = e.analyze(id, 1);
    let rows = e.segments(id).rows;
    assert_eq!(rows.len(), 6);
    for r in &rows {
        assert_eq!(r.origin, Some(SegmentOriginName::Listed));
        assert_eq!(place(r), (Some(0), None, None));
    }
}

/// Deux Period, segments reconstitués avant et après : la table garde l'ordre de lecture, chaque
/// ligne dit sa Period et son numéro, et les messages vont à leur segment.
#[covers("DASH.RECON.01", "DASH.PERIOD.01", "RPT.POS.02")]
#[test]
fn live_table_over_two_periods() {
    let e = corpus("dash_dynamic");
    // Segment listé de la Period 1, retiré : `dash-segment-unreachable` et `ott-segment-lost`.
    let listed = e.line("<Period", 1);
    assert!(listed > 1);
    let gone = "/seg-0-10.m4s";
    std::fs::remove_file(e.fx.dir.path().join(&gone[1..])).expect("segment");
    // Même Period, autre Representation : jamais dans la table de la première.
    std::fs::remove_file(e.fx.dir.path().join("seg-1-7.m4s")).expect("segment");
    let id = e.open();
    let v0 = e.analyze(id, 0);
    e.control(v0);
    e.index();
    let rows = e.segments(v0).rows;
    let numbers: Vec<_> = rows.iter().map(|r| r.number.expect("numéro")).collect();
    let mut sorted = numbers.clone();
    sorted.sort_unstable();
    assert_eq!(numbers, sorted, "ordre de lecture");
    assert_eq!(numbers.first(), Some(&1));
    let origin = |o| rows.iter().filter(|r| r.origin == Some(o)).count();
    let found = origin(SegmentOriginName::Reconstructed);
    assert!(found >= 5, "{rows:#?}");
    assert!(origin(SegmentOriginName::Computed) >= 4);
    let first = &rows[0];
    assert!(first.reconstructed && first.period == Some(0));
    let periods: Vec<_> = rows.iter().map(|r| r.period.expect("Period")).collect();
    assert!(
        periods.is_sorted() && periods.ends_with(&[1]),
        "{periods:?}"
    );
    // Le message du contrôle est compté sur sa ligne, elle seule.
    let k = numbers.iter().position(|&n| n == 10).expect("segment 10");
    let page = e.with_id(v0, "dash-segment-unreachable");
    let of_gone: Vec<_> = page.rows.iter().filter(|r| r.segment.is_some()).collect();
    assert_eq!(of_gone.len(), 1, "{:#?}", page.rows);
    assert_eq!(of_gone[0].segment, u32::try_from(k).ok());
    for (i, r) in rows.iter().enumerate() {
        assert_eq!(r.errors > 0, i == k, "segment {i} : {r:?}");
    }
    let lost = e.with_id(v0, "ott-segment-lost").rows;
    assert_eq!(lost.len(), 1);
    assert_eq!(lost[0].segment, u32::try_from(k).ok());
    // Reconstitution demandée : celle du contrôle.
    let again = e.t.reconstruct(v0, 0).expect("reconstruct");
    e.ready(again);
    let same: Vec<_> = e.segments(again).rows.iter().map(|r| r.number).collect();
    assert_eq!(same, numbers.iter().copied().map(Some).collect::<Vec<_>>());
}

/// Compte des segments de toute la table, par Period et par origine, quelle que soit la page lue.
#[covers("UI.DASH.SEG.01", "DASH.PERIOD.01")]
#[test]
fn segment_tallies_by_period_and_origin() {
    let e = corpus("dash_multiperiod");
    let id = e.open();
    let page = e.value(e.t.segments(id, 3, 1), JobResult::into_segments);
    assert_eq!(page.rows.len(), 1);
    let tally = |period, count, last: u64| SegmentTally {
        period,
        origin: SegmentOriginName::Computed,
        count,
        numbers: Some((1, last)),
        times: Some((0, (last - 1) * 2_000_000)),
    };
    assert_eq!(page.tallies, Some(vec![tally(0, 6, 6), tally(1, 5, 5)]));
    // Références d'un `sidx` : ni numéro ni instant.
    let e = corpus("dash_single_file");
    let id = e.open();
    let id = e.analyze(id, 1);
    let tallies = e.segments(id).tallies.expect("comptes");
    let got: Vec<_> = tallies
        .iter()
        .map(|t| (t.period, t.origin, t.count, t.numbers, t.times))
        .collect();
    assert_eq!(got, [(0, SegmentOriginName::Listed, 6, None, None)]);
    // Direct : reconstitués avant et après la fenêtre dans un seul compte par Period.
    let e = corpus("dash_dynamic");
    let id = e.open();
    let id = e.analyze(id, 0);
    let page = e.segments(id);
    let tallies = page.tallies.expect("comptes");
    let keys: Vec<_> = tallies.iter().map(|t| (t.period, t.origin)).collect();
    let mut once = keys.clone();
    once.dedup();
    assert_eq!(keys, once);
    assert!(keys.contains(&(0, SegmentOriginName::Reconstructed)));
    for t in &tallies {
        let own = |r: &&SegmentView| (r.period, r.origin) == (Some(t.period), Some(t.origin));
        let numbers: Vec<_> = page
            .rows
            .iter()
            .filter(own)
            .filter_map(|r| r.number)
            .collect();
        assert_eq!(numbers.len(), t.count as usize);
        assert_eq!(t.numbers, Some((numbers[0], numbers[numbers.len() - 1])));
    }
    assert_eq!(tallies.iter().map(|t| t.count).sum::<u32>(), page.total);
}

/// La limite de Period est l'une des limites de segment de la barre.
#[covers("DASH.PERIOD.01")]
#[test]
fn marks_name_the_period_boundary() {
    let e = corpus("dash_multiperiod");
    let id = e.open();
    let marks = e.value(e.t.ott_marks(id, 1000), JobResult::into_ott_marks);
    let periods: Vec<_> = marks
        .periods
        .expect("Period")
        .iter()
        .map(|p| (p.period, p.fraction))
        .collect();
    assert_eq!(periods, [(1, marks.boundaries[5])]);
    // Une seule Period : aucune limite, mais bien un MPD.
    let e = corpus("dash_template_time");
    let id = e.open();
    let id = e.analyze(id, 0);
    let marks = e.value(e.t.ott_marks(id, 1000), JobResult::into_ott_marks);
    assert_eq!(marks.periods, Some(Vec::new()));
}

/// Un événement du MPD est compté à part sur la ligne de son segment.
#[covers("DASH.EVENT.01")]
#[test]
fn segment_row_counts_its_manifest_events() {
    let e = corpus("dash_events");
    let id = e.open();
    let id = e.analyze(id, 0);
    let rows = Env::until("événements du MPD", || {
        let rows = e.segments(id).rows;
        (rows.iter().map(|r| r.events).sum::<u32>() >= 2).then_some(rows)
    });
    let said: Vec<_> = rows
        .iter()
        .filter_map(|r| Some((r.index, r.manifest_events?)))
        .collect();
    let events = e.value(
        e.t.events(
            id,
            1,
            100,
            None,
            Some(ma_engine::api::EventOrder::Seq),
            None,
        ),
        JobResult::into_events,
    );
    let mut wanted: Vec<(u32, u32)> = Vec::new();
    for ev in events
        .rows
        .iter()
        .filter(|e| matches!(e.source, EventSourceView::DashEvent { .. }))
    {
        let segment = ev.segment.expect("événement placé");
        match wanted.iter_mut().find(|w| w.0 == segment) {
            Some(w) => w.1 += 1,
            None => wanted.push((segment, 1)),
        }
    }
    assert_eq!(wanted.iter().map(|w| w.1).sum::<u32>(), 2);
    assert_eq!(said, wanted);
}

/// Chaque colonne de l'alignement nomme la base de son `AdaptationSet`.
#[covers("DASH.CHECK.06")]
#[test]
fn alignment_names_the_base_of_each_column() {
    let e = corpus("dash_dynamic");
    let id = e.open();
    e.control(id);
    let page = e.value(
        e.t.segment_alignment(id, 0, 1),
        JobResult::into_segment_alignment,
    );
    let sum = e.variants(id);
    let set = |v: u32| {
        let d = sum.variants[v as usize]
            .dash
            .as_ref()
            .expect("Representation");
        (d.period, d.aset)
    };
    let wanted: Vec<_> = page
        .variants
        .iter()
        .map(|&v| {
            *page
                .variants
                .iter()
                .find(|&&b| set(b) == set(v))
                .expect("base")
        })
        .collect();
    let distinct: std::collections::BTreeSet<_> = wanted.iter().collect();
    assert_eq!(distinct.len(), 2, "une base par Period");
    assert_eq!(page.bases, Some(wanted));
}

/// Une image dit son segment par la Period et le numéro ; la position d'une boîte aussi.
#[covers("SEG.TABLE.03", "DASH.PERIOD.01")]
#[test]
fn frame_segment_names_period_and_number() {
    let e = corpus("dash_multiperiod");
    let id = e.open();
    e.index();
    let video = e.t.session().file.expect("fichier").video.expect("vidéo");
    // Period 1 : 300 images avant elle, 50 par segment.
    let brief = Env::until("données d'image", || {
        let data = match e.t.frame_data(id, video, 360).ok()? {
            Reply::Ready { value, .. } => value,
            Reply::Deferred { session, job } => match e.t.job_result(session, job) {
                Ok(a) => a.value.into_frame_data()?,
                Err(_) => return None,
            },
        };
        data.segment
    });
    assert_eq!(
        (brief.index, brief.period, brief.number, brief.time),
        (7, Some(1), Some(2), Some(2_000_000))
    );
}

#[covers("DASH.CHECK.07")]
#[test]
fn alignment_rows_name_period_and_number() {
    let e = corpus("dash_dynamic");
    let id = e.open();
    e.control(id);
    let page = e.value(
        e.t.segment_alignment(id, 0, 100),
        JobResult::into_segment_alignment,
    );
    assert_eq!(page.variants, [0, 1, 2, 3, 4, 5]);
    let got: Vec<_> = page.rows.iter().map(|r| (r.period, r.number)).collect();
    let wanted: Vec<_> = got
        .iter()
        .map(|(p, n)| (p.is_some(), n.is_some()))
        .collect();
    assert!(
        !got.is_empty() && wanted.iter().all(|w| *w == (true, true)),
        "{got:?}"
    );
    assert_eq!(got[0], (Some(0), Some(6)));
    let numbers: Vec<_> = got.iter().map(|(_, n)| *n).collect();
    assert!(numbers.is_sorted(), "{numbers:?}");
}

/// Instants d'alignement dans la présentation, comme ceux des segments calculés : la 2e Period
/// commence à 12 s.
#[covers("DASH.CHECK.07")]
#[test]
fn alignment_starts_are_in_the_presentation() {
    let e = corpus("dash_multiperiod");
    let id = e.open();
    e.control(id);
    let page = e.value(
        e.t.segment_alignment(id, 0, 100),
        JobResult::into_segment_alignment,
    );
    let second = page.rows.iter().filter(|r| r.period == Some(1));
    let starts: Vec<_> = second.map(|r| r.starts_s[1]).collect();
    let computed = e.computed(id, 1, 0, 100).rows;
    let declared: Vec<_> = computed.iter().map(|r| Some(r.start_s)).collect();
    assert_eq!(declared[0], Some(12.0));
    assert_eq!(starts, declared);
}

// ------------------------------------------------------------------ résumé

/// R15 : le format vient du manifeste ; DASH : Period et ensembles résumés.
#[covers("DASH.VAR.04")]
#[test]
fn variants_format_dash() {
    use ma_testkit::hls::{HlsFixture, HlsSpec};
    let e = corpus("dash_multiperiod");
    let id = e.open();
    let sum = e.variants(id);
    assert_eq!(sum.format, Some(OttFormatName::Dash));
    let periods = sum.periods.expect("Period");
    let starts: Vec<_> = periods.iter().map(|p| (p.period, p.start_s)).collect();
    assert_eq!(starts, [(0, 0.0), (1, 12.0)]);
    let sets = sum.sets.expect("ensembles");
    let codecs: Vec<_> = sets
        .iter()
        .map(|s| (s.period, s.aset, s.codecs.as_deref()))
        .collect();
    assert_eq!(
        codecs,
        [
            (0, 0, Some("avc1.64001e")),
            (0, 1, Some("mp4a.40.2")),
            (1, 0, Some("hvc1")),
            (1, 1, Some("mp4a.40.2")),
        ]
    );
    let rows: Vec<_> = sum.variants.iter().map(|v| v.codecs.as_deref()).collect();
    assert_eq!(rows, [Some("avc1.64001e"), Some("hvc1")]);
    // Un rendu dit sa Period, son ensemble et ses segments, comme une variante.
    let audio: Vec<_> = sum
        .renditions
        .iter()
        .filter_map(|r| r.dash.as_ref())
        .map(|d| (d.period, d.aset, d.rep_id.as_str(), d.segments))
        .collect();
    assert_eq!(audio, [(0, 1, "2", Some(6)), (1, 1, "p1-1", Some(5))]);
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let id = e.t.open(&fx.dir().join(fx.master()), None);
    e.ready(id);
    let sum = e.variants(id);
    assert_eq!(sum.format, Some(OttFormatName::Hls));
    assert!(sum.periods.is_none() && sum.variants[0].dash.is_none());
}

/// Débit et protection de chaque Representation, rendu audio compris (son nœud n'a ni l'un ni
/// l'autre ailleurs).
#[covers("DASH.ENC.01")]
#[test]
fn rep_tells_its_bandwidth_and_protection() {
    let e = corpus("dash_multiperiod");
    let id = e.open();
    let root = e.structure(id).root;
    let audio = rep_info(find(&root, "rendition:0"));
    assert!(audio.bandwidth.is_some_and(|b| b > 0) && !audio.protected);
    assert_eq!(
        rep_info(find(&root, "variant:1")).bandwidth,
        e.variants(id).variants[1].bandwidth
    );
    let e = corpus("dash_protected");
    let id = e.open();
    let sum = e.variants(id);
    let video = sum.variants.iter().filter_map(|v| v.dash.as_ref());
    let audio = sum.renditions.iter().filter_map(|r| r.dash.as_ref());
    let protected: Vec<_> = video.chain(audio).map(|d| d.protected).collect();
    assert_eq!(protected, [true, true]);
}

/// Un contrôle DASH ne rend aucun message HLS ; un message d'un rendu est à son rendu.
#[covers("DASH.CHECK.05")]
#[test]
fn rendition_messages_stay_on_their_node() {
    let mut s = DashSpec::new("dash_template_number");
    s.removed = vec![("2".to_owned(), 4)];
    let e = env(&s);
    let id = e.open();
    e.control(id);
    let sum = e.variants(id);
    assert_eq!(sum.renditions[0].led, ma_engine::api::NodeState::Error);
    assert!(sum.variants.iter().all(|v| v.errors == 0));
    let root = e.structure(id).root;
    assert_eq!(find(&root, "rendition:0").errors, 1);
    // Rendu ouvert : le message est à sa ligne.
    let id = e.t.analyze_rendition(id, 0).expect("analyze_rendition");
    e.ready(id);
    let errors: Vec<_> = e.segments(id).rows.iter().map(|r| r.errors).collect();
    assert_eq!(errors, [0, 0, 0, 1, 0, 0]);
    e.control(id);
    let rows = e.report(id, ReportFilter::default()).rows;
    assert!(
        rows.iter()
            .all(|r| !r.description.id.starts_with("hls-") && r.family != FamilyName::Hls),
        "{rows:#?}"
    );
}

/// Export du rapport : l'élément du MPD ne casse pas les écritures existantes.
#[covers("RPT.POS.02")]
#[test]
fn report_export_of_a_mpd() {
    let e = corpus("dash_template_number");
    let id = e.open();
    e.control(id);
    let export = |filter| {
        let path = e.t.files.path().join("rapport.txt");
        let a =
            e.t.export_report(
                id,
                ReportExport {
                    format: ExportFormat::Text,
                    path: path.display().to_string(),
                    filter,
                    lang: Some(Locale::Fr),
                },
            )
            .expect("export");
        let end = common::wait_job(&e.t.rx, a.value.job, WAIT);
        assert_eq!(end.state, JobState::Done, "{end:?}");
        std::fs::read_to_string(path).expect("rapport")
    };
    let text = export(ReportFilter::default());
    assert!(text.lines().count() > 7, "{text}");
    // Un MPD n'est pas un maître (T13-6).
    let text = export(ReportFilter {
        manifest: Some(master(1, "MPD")),
        ..ReportFilter::default()
    });
    assert!(text.contains("MPD") && !text.contains("Maître"), "{text}");
}

/// Segment absent de la base : placé par ses voisins comme pour le message, son début reste inconnu,
/// et l'écart de l'autre Representation est dit (rapport, alignement et synthèse d'accord).
#[covers("DASH.CHECK.06")]
#[test]
fn alignment_judges_a_segment_missing_from_the_base() {
    let e = corpus("dash_faults");
    let id = e.open();
    e.control(id);
    assert_eq!(e.with_id(id, "dash-segment-misaligned").rows.len(), 1);
    let page = e.value(
        e.t.segment_alignment(id, 0, 100),
        JobResult::into_segment_alignment,
    );
    let row = &page.rows[2];
    assert_eq!((row.number, row.starts_s[0]), (Some(3), None));
    assert_eq!(row.offsets_ms, [None, Some(200.0)]);
    assert_eq!(row.out_of_tolerance, [false, true]);
    let misaligned: Vec<_> = e
        .variants(id)
        .variants
        .iter()
        .map(|v| v.misaligned)
        .collect();
    assert_eq!(misaligned, [0, 1]);
}

/// Deux `AdaptationSet` vidéo : `0` en segments de 2 s numérotés de 1, `1` en segments de 4 s
/// numérotés de 10, d'une autre échelle de temps.
fn two_video_sets() -> Env {
    let e = env(&spec(
        "dash_template_number",
        &[
            (
                r#"<Representation id="1""#,
                r#"</AdaptationSet><AdaptationSet id="5" contentType="video" segmentAlignment="true"><Representation id="1""#,
            ),
            (
                r#"height="180" sar="1:1">
				<SegmentTemplate timescale="1000000" duration="2000000" initialization="init-$RepresentationID$.m4s" media="seg-$RepresentationID$-$Number$.m4s" startNumber="1">"#,
                r#"height="180" sar="1:1">
				<SegmentTemplate timescale="1000" duration="4000" initialization="init-$RepresentationID$.m4s" media="long-$Number$.m4s" startNumber="10">"#,
            ),
        ],
    ));
    let dir = e.fx.dir.path();
    for k in 0..3u64 {
        let mut long = std::fs::read(e.fx.path("1", 2 * k + 1)).expect("segment");
        long.extend(std::fs::read(e.fx.path("1", 2 * k + 2)).expect("segment"));
        std::fs::write(dir.join(format!("long-{}.m4s", 10 + k)), long).expect("segment");
    }
    e
}

/// Chaque colonne nomme son propre segment, et dit quand elle n'en a pas à ce rang.
#[covers("DASH.CHECK.06")]
#[test]
fn alignment_names_the_segment_of_each_column() {
    let e = two_video_sets();
    let id = e.open();
    e.control(id);
    let page = e.value(
        e.t.segment_alignment(id, 0, 100),
        JobResult::into_segment_alignment,
    );
    assert_eq!(page.bases, Some(vec![0, 1]));
    let place = |number, time| {
        Some(SegmentPlace {
            number: Some(number),
            time: Some(time),
        })
    };
    let long = [
        place(10, 0),
        place(11, 4_000),
        place(12, 8_000),
        None,
        None,
        None,
    ];
    let wanted: Vec<_> = (0..6u64)
        .zip(long)
        .map(|(k, b)| Some(vec![place(k + 1, k * 2_000_000), b]))
        .collect();
    let got: Vec<_> = page.rows.iter().map(|r| r.places.clone()).collect();
    assert_eq!(got, wanted);
    let starts: Vec<_> = page.rows.iter().map(|r| r.starts_s[1]).collect();
    assert_eq!(starts, [Some(0.0), Some(4.0), Some(8.0), None, None, None]);
    // Representation d'une autre Period : aucun segment dans celle-ci.
    let e = corpus("dash_multiperiod");
    let id = e.open();
    e.control(id);
    let page = e.value(
        e.t.segment_alignment(id, 0, 100),
        JobResult::into_segment_alignment,
    );
    for r in &page.rows {
        let has: Vec<_> = r.places.iter().flatten().map(Option::is_some).collect();
        assert_eq!(has, [r.period == Some(0), r.period == Some(1)]);
    }
}

/// Segments d'un index : ils existent, sans numéro ni instant ; ceux d'une autre Representation du
/// même groupe aussi.
#[covers("DASH.CHECK.06", "DASH.SEG.04")]
#[test]
fn alignment_places_of_indexed_segments_have_no_number() {
    let e = corpus("dash_single_file");
    let id = e.open();
    e.control(id);
    let page = e.value(
        e.t.segment_alignment(id, 0, 100),
        JobResult::into_segment_alignment,
    );
    assert_eq!(page.rows.len(), 6);
    for r in &page.rows {
        assert_eq!(r.places, Some(vec![Some(SegmentPlace::default()); 2]));
    }
}

/// Le chemin d'un `Event` est celui de son élément (nommé par son `@id`), sous un `AdaptationSet`
/// aussi.
#[covers("DASH.EVENT.01", "RPT.POS.02")]
#[test]
fn event_source_gives_the_path_of_its_element() {
    let e = env(&spec(
        "dash_events",
        &[(
            r#"<InbandEventStream schemeIdUri="urn:scte:scte35:2013:bin" value="" />"#,
            r#"<InbandEventStream schemeIdUri="urn:scte:scte35:2013:bin" value="" /><EventStream schemeIdUri="urn:demo" timescale="1"><Event presentationTime="4" id="own"/></EventStream>"#,
        )],
    ));
    let id = e.open();
    let id = e.analyze(id, 0);
    e.index();
    let page = e.value(
        e.t.events(
            id,
            1,
            100,
            None,
            Some(ma_engine::api::EventOrder::Seq),
            None,
        ),
        JobResult::into_events,
    );
    let mut got: Vec<_> = page
        .rows
        .into_iter()
        .filter_map(|r| match r.source {
            EventSourceView::DashEvent { stream, path, .. } => Some((r.id?, stream, path?)),
            _ => None,
        })
        .collect();
    got.sort();
    let row = |id: &str, stream, path: &str| (id.to_owned(), stream, path.to_owned());
    assert_eq!(
        got,
        [
            row("1", 0, "Period[0]/EventStream[0]/Event[1]"),
            row("2", 0, "Period[0]/EventStream[0]/Event[2]"),
            row(
                "own",
                1,
                "Period[0]/AdaptationSet[0]/EventStream[0]/Event[own]"
            ),
        ]
    );
}

/// Index illisible : dit de cette Representation seule, jamais « à lire ».
#[covers("DASH.SEG.04")]
#[test]
fn unreadable_index_is_said() {
    let e = env(&spec(
        "dash_single_file",
        &[(r#"indexRange="801-912""#, r#"indexRange="0-40""#)],
    ));
    let id = e.open();
    e.control(id);
    let said = |id| {
        let sum = e.variants(id);
        let of = |v: &ma_engine::api::VariantSummaryRow| {
            let d = v.dash.clone().expect("Representation");
            (d.index_failed, d.index_pending, d.segments)
        };
        sum.variants.iter().map(of).collect::<Vec<_>>()
    };
    let wanted = [(true, false, None), (false, false, Some(6))];
    assert_eq!(said(id), wanted);
    let id = e.analyze(id, 0);
    assert_eq!(said(id), wanted);
}

/// Frise de deux Period : chaque fragment à sa place dans la présentation, `tfdt_s` tel que lu, que
/// le média de la 2e Period commence à 0 ou à 4 s (`presentationTimeOffset`).
#[covers("MP4.PARSE.03", "DASH.PERIOD.01")]
#[test]
fn fragment_timeline_is_placed_in_the_presentation() {
    let init = r#"initialization="p1/init-0.m4s""#;
    let with_offset = format!(r#"{init} presentationTimeOffset="4000000""#);
    let mut shifted = spec("dash_multiperiod", &[(init, &with_offset)]);
    // 4 s à 12 800 Hz.
    shifted.tfdt_shift = (1..=5).map(|n| (("p1-0".to_owned(), n), 51_200)).collect();
    // Décodage : 80 ms avant la présentation (deux images B, liste d'édition).
    let near = |got: Vec<f64>, wanted: &[f64]| {
        let same = got
            .iter()
            .zip(wanted)
            .all(|(a, b)| (a + 0.08 - b).abs() < 1e-3);
        assert!(got.len() == wanted.len() && same, "{got:?} ≠ {wanted:?}");
    };
    for (spec, raw) in [(spec("dash_multiperiod", &[]), 0.0), (shifted, 4.0)] {
        let e = env(&spec);
        let id = e.open();
        let id = e.analyze(id, 0);
        e.index();
        let read = |from, to| {
            e.value(
                e.t.fragment_timeline(id, from, to),
                JobResult::into_fragment_timeline,
            )
        };
        let all = read(None, None);
        let tfdt: Vec<_> = (0..6).map(|k| f64::from(k) * 2.0).collect();
        let second = (0..5).map(|k| raw + f64::from(k) * 2.0);
        near(
            all.blocks.iter().filter_map(|b| b.tfdt_s).collect(),
            &tfdt.iter().copied().chain(second).collect::<Vec<_>>(),
        );
        let placed: Vec<_> = (0..11).map(|k| f64::from(k) * 2.0).collect();
        near(
            all.blocks.iter().filter_map(|b| b.start_s).collect(),
            &placed,
        );
        // Aucun trou annoncé, à la limite des Period non plus.
        assert!(
            all.blocks
                .iter()
                .all(|b| b.gap_s.is_none_or(|g| g.abs() < 1e-3))
        );
        // Fenêtre dans la présentation : 1er segment de la 2e Period.
        let w = read(Some(12.0), Some(13.0));
        assert_eq!(
            w.blocks.iter().map(|b| b.segment).collect::<Vec<_>>(),
            [Some(6)]
        );
    }
}

/// Banc du sondage (M8d, Tâche 18, question Q6 ; `docs/21-mesures-m8d.md`), hors de la CI : durée du
/// contrôle de fond d'un gros MPD, tous segments sondés, réponses retardées de 1 et 20 ms. Une ligne
/// JSON par essai. Lancement, en release :
/// `MA_BENCH_DASH_DIR=<dash-open> cargo test --release -p ma-engine --features
/// ma-engine/bench,ma-ffmpeg/<ffmpegN> --test dash_api -- --ignored --nocapture dash_probe_bench`.
#[cfg(feature = "bench")]
#[ignore = "banc : dizaines de milliers de requêtes"]
#[test]
fn dash_probe_bench() {
    let dir = std::env::var_os("MA_BENCH_DASH_DIR").expect("MA_BENCH_DASH_DIR");
    for (mpd, latency_ms) in [("number", 1), ("number", 20), ("capped", 1)] {
        let server = TestServer::start(std::path::PathBuf::from(&dir));
        server.fault("*", Fault::Latency(Duration::from_millis(latency_ms)));
        let t = engine_with_hooks(TestHooks::default());
        let started = Instant::now();
        let id = t
            .open_url(server.url(&format!("/{mpd}.mpd")).as_str())
            .expect("open_url");
        let state = loop {
            assert!(
                started.elapsed() < Duration::from_mins(10),
                "contrôle trop long"
            );
            let all = t.analyses(id).map(|a| a.value.analyses).unwrap_or_default();
            let run = all.into_iter().find(|a| a.kind == AnalysisKind::Manifest);
            match run.and_then(|a| a.current) {
                Some(c) if c.state != RunState::Running => break c.state,
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        println!(
            "{{\"mpd\":\"{mpd}\",\"latency_ms\":{latency_ms},\"state\":\"{state:?}\",\"control_ms\":{},\"requests\":{}}}",
            started.elapsed().as_millis(),
            server.requests().len(),
        );
    }
}
