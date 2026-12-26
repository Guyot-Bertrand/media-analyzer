//! Copie locale d'un contenu DASH (`ma_open::ott::copy::plan_dash`, M8d, `NET.DL.03`) contre le
//! serveur de test local, sur les MPD du corpus. Aucune requête ne sort de la machine ; chaque
//! copie est écrite dans un dossier temporaire supprimé à la fin.

#![allow(clippy::assert_is_empty)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ma_core::{Family, Message, Severity};
use ma_dash::{ContentKind, RepRef};
use ma_net::{HttpClient, HttpConfig, NetErrorKind};
use ma_open::ott::copy::{
    BudgetCause, CopyBudget, CopyError, CopyKind, CopyOutcome, CopyPlan, DISK_BLOCK,
    DashCopyChoice, LocationCause, MissingReason, PlanLimits, REFUSED_URI, check_plan_location,
    plan_dash, plan_dash_with, read_origin, run_copy, write_origin,
};
use ma_open::ott::{
    ControlEvent, ControlOptions, DashClock, DashControl, DashIndexes, NET_CONNECTIONS,
    NetResolver, OttManifest, VariantInput, VariantRef, open_dash_manifest,
};
use ma_open::{FsResolver, Location, OpenError, Resolver};
use ma_store::{MessageFilter, PageFrom};
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::http::{Fault, TestServer};
use ma_trace::covers;

/// Budget d'octets sans effet (copies de quelques Mio).
const NO_LIMIT: u64 = 1 << 40;

const ALL: DashCopyChoice = DashCopyChoice {
    reps: None,
    audio: true,
    text: true,
    images: true,
};

fn client() -> HttpClient {
    HttpClient::new(HttpConfig::default()).unwrap()
}

fn replace(from: &str, to: &str) -> MpdEdit {
    MpdEdit::Replace {
        from: from.to_owned(),
        to: to.to_owned(),
    }
}

struct At(ma_dash::DateTime);

impl DashClock for At {
    fn now(&self) -> ma_dash::DateTime {
        self.0
    }
}

/// Segments de la table et messages de `which`, ouvert dans la copie `m`.
fn open_copied(m: &Arc<OttManifest>, which: VariantRef) -> Result<(u32, Vec<String>), OpenError> {
    let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
    let store = ws.create_store(ma_store::StoreOptions::default()).unwrap();
    // Fenêtre d'un direct : celle de l'heure de la copie, comme le moteur.
    let indexes = DashIndexes::default();
    if let Some(at) = m.local_copy.as_ref().and_then(|c| c.at) {
        indexes.live_time(&At(at));
    }
    let input = VariantInput {
        resolver: Arc::new(FsResolver),
        cache: ws.create_seg_cache().unwrap(),
        cancel: Arc::new(AtomicBool::new(false)),
        workspace: ws,
        reconstructed: None,
        dash_indexes: Some(Arc::new(indexes)),
    };
    ma_open::Registry::mvp()
        .open_variant(m, which, input, store)
        .map(|media| {
            let rows = media.ott().and_then(|o| o.table.as_ref());
            let rows = rows.map_or(0, |t| t.len());
            media.store().flush().unwrap();
            let msgs = media
                .store()
                .messages(&MessageFilter::default(), PageFrom::Start, 1000)
                .unwrap();
            media.close();
            (rows, msgs.iter().map(|m| m.id.clone()).collect())
        })
}

/// Serveur d'un MPD du corpus et destination vide.
struct Env {
    server: TestServer,
    fx: DashFixture,
    out: tempfile::TempDir,
}

fn env(source: &str, edits: Vec<MpdEdit>) -> Env {
    let mut spec = DashSpec::new(source);
    spec.edits = edits;
    let fx = DashFixture::build(&spec);
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let out = tempfile::tempdir().unwrap();
    std::fs::create_dir(out.path().join("dest")).unwrap();
    Env { server, fx, out }
}

impl Env {
    fn dest(&self) -> PathBuf {
        self.out.path().join("dest")
    }

    fn host(&self) -> PathBuf {
        self.dest()
            .join(format!("127.0.0.1:{}", self.server.port()))
    }

    fn try_plan(&self, choice: &DashCopyChoice) -> Result<CopyPlan, CopyError> {
        let url = self.server.url("/manifest.mpd");
        plan_dash(&client(), &url, choice, &AtomicBool::new(false))
    }

    fn plan(&self, choice: &DashCopyChoice) -> CopyPlan {
        self.try_plan(choice).expect("plan")
    }

    fn copy(&self, plan: &CopyPlan) -> CopyOutcome {
        run_copy(
            &client(),
            plan,
            &self.dest(),
            NET_CONNECTIONS,
            &NO_LIMIT,
            &AtomicBool::new(false),
            &|_| {},
        )
        .expect("copie")
    }

    fn served(&self) -> Vec<u8> {
        std::fs::read(&self.fx.mpd).unwrap()
    }

    /// Chemins demandés par `GET`, triés.
    fn gets(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .server
            .requests()
            .into_iter()
            .filter(|(m, _, _)| m == "GET")
            .map(|(_, p, _)| p)
            .collect();
        v.sort();
        v
    }
}

/// Fichiers sous `dir`, relatifs à lui, triés.
fn walk(dir: &Path) -> Vec<String> {
    let (mut out, mut stack) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p.strip_prefix(dir).unwrap().to_str().unwrap().to_owned());
            }
        }
    }
    out.sort();
    out
}

fn open(at: &Location) -> Arc<OttManifest> {
    let resolver: Arc<dyn Resolver> = match at {
        Location::File(_) => Arc::new(FsResolver),
        _ => Arc::new(NetResolver::remote(
            Arc::new(client()),
            Arc::new(AtomicBool::new(false)),
            Arc::new(FsResolver),
        )),
    };
    open_dash_manifest(at, &resolver, &AtomicBool::new(false)).expect("ouverture")
}

/// Contrôle d'une copie, sans réseau.
fn control(m: &OttManifest) -> Vec<Message> {
    let mut out = Vec::new();
    DashControl::run(
        m,
        &ControlOptions::default(),
        &DashIndexes::default(),
        &(Arc::new(FsResolver) as Arc<dyn Resolver>),
        &AtomicBool::new(false),
        &mut |e| {
            if let ControlEvent::Message(m) = e {
                out.push(m);
            }
        },
    );
    out
}

fn ids(msgs: &[Message]) -> Vec<&'static str> {
    msgs.iter().map(|m| m.id).collect()
}

fn rep(set: u32, rep: u32) -> RepRef {
    RepRef {
        period: 0,
        set,
        rep,
    }
}

fn only(reps: Vec<RepRef>) -> DashCopyChoice {
    DashCopyChoice {
        reps: Some(reps),
        audio: false,
        text: false,
        images: false,
    }
}

/// Toutes les Representations : arborescence du serveur, MPD identique octet pour octet, copie qui
/// s'ouvre hors ligne et donne le même arbre.
#[covers("NET.DL.03")]
#[test]
fn copy_template_and_open() {
    let e = env("dash_template_number", vec![]);
    let p = e.plan(&ALL);
    assert_eq!(p.reps.len(), 3);
    assert!(p.reps.iter().all(|r| r.chosen));
    assert!(p.variants.is_empty());
    assert!(!p.manifest_rewritten() && !p.live && p.missing.is_empty());
    assert_eq!((p.online, p.xlinks), (0, 0));
    let out = e.copy(&p);
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    assert_eq!((out.online, out.live), (0, false));
    assert_eq!(out.manifest, e.host().join("manifest.mpd"));
    assert_eq!(std::fs::read(&out.manifest).unwrap(), e.served());
    let mut want = walk(e.fx.dir.path());
    want.push("manifest.mpd.media-analyzer-origin".into());
    want.sort();
    assert_eq!(walk(&e.host()), want);

    let remote = open(&Location::Url(e.server.url("/manifest.mpd")));
    let before = e.server.requests().len();
    let local = open(&Location::File(out.manifest));
    let tree = |m: &OttManifest| {
        let v = |x: &ma_open::ott::OttVariant| (x.bandwidth, x.resolution);
        (
            m.variants.iter().map(v).collect::<Vec<_>>(),
            m.renditions.len(),
        )
    };
    assert_eq!(tree(&local), tree(&remote));
    let msgs = local.finding_messages();
    let copy = msgs.iter().find(|m| m.id == "ott-local-copy").unwrap();
    assert_eq!(copy.family, Family::Dash);
    assert!(!ids(&control(&local)).contains(&"dash-segment-unreachable"));
    assert_eq!(e.server.requests().len(), before, "copie lue hors ligne");
}

/// `BaseURL` absolue vers un second hôte : chemin relatif, même ligne pour chaque élément, original
/// gardé et montré à la réouverture.
#[covers("NET.DL.03")]
#[test]
fn rewrite_absolute_baseurl_same_lines() {
    let other = DashFixture::build(&DashSpec::new("dash_template_number"));
    let cdn = TestServer::start(other.dir.path().to_path_buf());
    let base = format!(
        "<Period id=\"0\" start=\"PT0.0S\"><BaseURL>http://127.0.0.1:{}/</BaseURL>",
        cdn.port()
    );
    let e = env(
        "dash_template_number",
        vec![replace("<Period id=\"0\" start=\"PT0.0S\">", &base)],
    );
    let p = e.plan(&ALL);
    assert!(p.manifest_rewritten());
    assert_eq!(p.online, 0);
    let out = e.copy(&p);
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    let text = std::fs::read_to_string(&out.manifest).unwrap();
    let served = String::from_utf8(e.served()).unwrap();
    assert!(
        text.contains(&format!("<BaseURL>../127.0.0.1:{}/</BaseURL>", cdn.port())),
        "{text}"
    );
    let changed = |(a, b): (&str, &str)| a != b;
    assert_eq!(text.lines().count(), served.lines().count());
    assert_eq!(
        text.lines()
            .zip(served.lines())
            .filter(|x| changed(*x))
            .count(),
        1
    );
    let orig = e.host().join("manifest.mpd.orig");
    assert_eq!(std::fs::read(orig).unwrap(), e.served());
    let there = e
        .dest()
        .join(format!("127.0.0.1:{}/seg-0-1.m4s", cdn.port()));
    assert!(there.is_file());
    let m = open(&Location::File(out.manifest));
    assert_eq!(m.original_text("master"), Some(served));
}

/// `SegmentBase` : chaque fichier téléchargé une fois, entier, MPD non modifié ; estimation tirée
/// du `Content-Length`.
#[covers("NET.DL.03")]
#[test]
fn segment_base_whole_file() {
    let e = env("dash_single_file", vec![]);
    let p = e.plan(&ALL);
    let size = |n: u32| {
        let f = e.fx.dir.path().join(format!("manifest-stream{n}.mp4"));
        std::fs::metadata(f).unwrap().len()
    };
    assert_eq!(p.estimate_bytes, size(0) + size(1) + size(2));
    assert!(!p.manifest_rewritten());
    let out = e.copy(&p);
    assert!(out.missing.is_empty());
    assert_eq!(std::fs::read(&out.manifest).unwrap(), e.served());
    let mut want = vec!["/manifest.mpd".to_owned()];
    want.extend((0..3).map(|n| format!("/manifest-stream{n}.mp4")));
    want.sort();
    assert_eq!(e.gets(), want);

    // Sans `HEAD` : débit × durée.
    for n in 0..3 {
        let f = Fault::OnHead(Box::new(Fault::Status(405)));
        e.server.fault(&format!("/manifest-stream{n}.mp4"), f);
    }
    assert_eq!(e.plan(&ALL).estimate_bytes, 1_464_000 * 12 / 8);
}

/// Un `xlink` n'est ni résolu ni copié, et le MPD copié le dit ; un MPD dynamique est un
/// instantané, avec l'avertissement du direct.
#[covers("NET.DL.03")]
#[test]
fn xlink_and_dynamic_messages() {
    let end = "</Period>";
    let e = env(
        "dash_template_number",
        vec![replace(
            end,
            "</Period><Period xlink:href=\"more.xml\" xlink:actuate=\"onLoad\"/>",
        )],
    );
    let p = e.plan(&ALL);
    assert_eq!(p.xlinks, 1);
    let out = e.copy(&p);
    assert!(!e.gets().iter().any(|g| g.contains("more.xml")));
    let m = open(&Location::File(out.manifest));
    let msgs = m.finding_messages();
    let x = msgs.iter().find(|m| m.id == "dash-xlink-unresolved");
    assert_eq!(x.map(|m| m.severity), Some(Severity::Info));

    let e = env("dash_dynamic", vec![]);
    let p = e.plan(&ALL);
    assert!(p.live);
    let out = e.copy(&p);
    assert!(out.live);
    assert!(read_origin(&out.manifest).unwrap().live);
    let m = open(&Location::File(out.manifest));
    let msgs = ids(&m.finding_messages());
    assert!(msgs.contains(&"ott-local-copy-live"), "{msgs:?}");
    assert!(msgs.contains(&"dash-live-mpd"), "{msgs:?}");
}

/// Direct à `@duration`, ou à timeline sans fin : la fenêtre est celle de l'heure de la copie, gardée avec son origine ; la
/// copie rouverte plus tard désigne les mêmes segments.
#[covers("NET.DL.03")]
#[test]
fn live_window_is_kept_with_the_copy() {
    let end = "startNumber=\"1\">\n\t\t\t\t</SegmentTemplate>";
    let open = r#"startNumber="1"><SegmentTimeline><S t="0" d="2000000" r="-1"/></SegmentTimeline></SegmentTemplate>"#;
    live_window_is_kept(vec![]);
    live_window_is_kept(vec![replace(end, open)]);
}

/// MPD de `dash_template_number` rendu en direct commencé il y a 9 s, fenêtre de 4 s, Period de durée
/// inconnue.
fn made_live() -> MpdEdit {
    let start = std::time::SystemTime::now() - Duration::from_secs(9);
    let start = start.duration_since(std::time::UNIX_EPOCH).unwrap();
    let start = ma_dash::format_datetime(ma_dash::DateTime {
        unix_ns: i128::try_from(start.as_nanos()).unwrap(),
    });
    replace(
        "type=\"static\"\n\tmediaPresentationDuration=\"PT12.0S\"",
        &format!(
            "type=\"dynamic\"\n\tavailabilityStartTime=\"{start}\" timeShiftBufferDepth=\"PT4S\""
        ),
    )
}

fn live_window_is_kept(mut edits: Vec<MpdEdit>) {
    edits.push(made_live());
    let e = env("dash_template_number", edits);
    let p = e.plan(&only(vec![rep(0, 0)]));
    let segments = p.items.iter().filter(|i| i.kind == CopyKind::Segment);
    let segments = segments.count();
    assert!((1..=3).contains(&segments), "{:?}", p.items);
    let out = e.copy(&p);
    let at = read_origin(&out.manifest).unwrap().at.expect("heure");
    let m = open(&Location::File(out.manifest));
    let window = ma_open::ott::live_window(m.dash().unwrap(), rep(0, 0), at).unwrap();
    assert_eq!(window.end - window.start, segments as u64);
}

/// Modèle de chaque Representation de `dash_template_number`, et le même à timeline sans fin.
const TEMPLATE: &str = "<SegmentTemplate timescale=\"1000000\" duration=\"2000000\" initialization=\"init-$RepresentationID$.m4s\" media=\"seg-$RepresentationID$-$Number$.m4s\" startNumber=\"1\">\n\t\t\t\t</SegmentTemplate>";
const ENDLESS: &str = "<SegmentTemplate timescale=\"1000000\" initialization=\"init-$RepresentationID$.m4s\" media=\"seg-$RepresentationID$-$Number$.m4s\" startNumber=\"1\"><SegmentTimeline><S t=\"0\" d=\"2000000\" r=\"-1\"/></SegmentTimeline></SegmentTemplate>";

/// Copie d'un direct sans l'init : les segments de sa fenêtre y sont, elle s'ouvre avec sa table,
/// d'office comme avant.
#[covers("NET.DL.03", "DASH.VAR.04")]
#[test]
fn live_copy_without_its_init_opens() {
    for template in [TEMPLATE, ENDLESS] {
        let second = format!(
            "<Representation id=\"1\" mimeType=\"video/mp4\" codecs=\"avc1.64000c\" bandwidth=\"400000\" width=\"320\" height=\"180\" sar=\"1:1\">\n\t\t\t\t{TEMPLATE}\n\t\t\t</Representation>"
        );
        let edits = vec![
            replace(&second, ""),
            replace(TEMPLATE, template),
            made_live(),
        ];
        let e = env("dash_template_number", edits);
        let out = e.copy(&e.plan(&only(vec![rep(0, 0)])));
        std::fs::remove_file(e.host().join("init-0.m4s")).unwrap();
        let m = open(&Location::File(out.manifest));
        assert_eq!(m.auto_variant(), Some(VariantRef::Variant(0)), "{template}");
        let (rows, msgs) = open_copied(&m, VariantRef::Variant(0)).expect("copiée");
        assert!((1..=3).contains(&rows), "{rows} : {template}");
        assert!(msgs.iter().any(|m| m == "ott-segment-lost"), "{msgs:?}");
    }
}

/// Copie d'un direct, modèle partagé : la Representation non copiée le dit. Sans l'heure de la
/// copie, sa fenêtre est inconnue : rien n'est affirmé.
#[covers("NET.DL.03")]
#[test]
fn live_shared_template_not_copied_says_so() {
    let set = "par=\"16:9\">";
    for template in [TEMPLATE, ENDLESS] {
        let edits = vec![
            replace(TEMPLATE, ""),
            replace(TEMPLATE, ""),
            replace(set, &format!("{set}{template}")),
            made_live(),
        ];
        let e = env("dash_template_number", edits);
        let out = e.copy(&e.plan(&only(vec![rep(0, 1)])));
        let at = Location::File(out.manifest.clone());
        let m = open(&at);
        assert!(open_copied(&m, VariantRef::Variant(1)).is_ok());
        let err = open_copied(&m, VariantRef::Variant(0)).expect_err("pas copiée");
        assert!(matches!(err, OpenError::NotCopied), "{err:?} : {template}");

        let mut origin = read_origin(&out.manifest).unwrap();
        origin.at = None;
        write_origin(&out.manifest, &origin).unwrap();
        let r = open_copied(&open(&at), VariantRef::Variant(0));
        assert!(!matches!(r, Err(OpenError::NotCopied)), "{template}");
    }
}

/// Une Representation cochée sur trois : ses seuls fichiers, son seul débit, plus l'audio s'il est
/// coché.
#[covers("NET.DL.03")]
#[test]
fn chosen_reps_only() {
    let e = env("dash_template_number", vec![]);
    let mut choice = only(vec![rep(0, 1)]);
    let p = e.plan(&choice);
    assert_eq!(p.estimate_bytes, 400_000 * 12 / 8);
    assert_eq!(
        p.reps
            .iter()
            .map(|r| (r.id.as_str(), r.kind, r.chosen))
            .collect::<Vec<_>>(),
        [
            ("0", ContentKind::Video, false),
            ("1", ContentKind::Video, true),
            ("2", ContentKind::Audio, false)
        ]
    );
    assert_eq!(p.reps[0].resolution, Some((640, 360)));
    let out = e.copy(&p);
    let files = walk(&e.host());
    let media: Vec<&String> = files.iter().filter(|f| f.contains(".m4s")).collect();
    assert_eq!(media.len(), 1 + 6, "{files:?}");
    let chosen = |f: &str| f == "init-1.m4s" || f.starts_with("seg-1-");
    assert!(media.iter().all(|f| chosen(f)), "{files:?}");
    assert!(out.missing.is_empty());
    choice.audio = true;
    assert_eq!(e.plan(&choice).estimate_bytes, 464_000 * 12 / 8);
}

/// Modèle partagé (Ruling 57) : la Representation non copiée donne un seul message d'information ;
/// un fichier manquant d'une Representation copiée reste une erreur.
#[covers("NET.DL.03")]
#[test]
fn shared_template_not_copied_is_one_info() {
    let tpl = "<SegmentTemplate timescale=\"1000000\" duration=\"2000000\" initialization=\"init-$RepresentationID$.m4s\" media=\"seg-$RepresentationID$-$Number$.m4s\" startNumber=\"1\">\n\t\t\t\t</SegmentTemplate>";
    let set = "par=\"16:9\">";
    let e = env(
        "dash_template_number",
        vec![
            replace(tpl, ""),
            replace(tpl, ""),
            replace(set, &format!("{set}{tpl}")),
        ],
    );
    let mut choice = only(vec![rep(0, 1)]);
    choice.audio = true;
    let out = e.copy(&e.plan(&choice));
    std::fs::remove_file(e.host().join("seg-1-3.m4s")).unwrap();
    let copied = open(&Location::File(out.manifest));
    // L'ouvrir dit la vraie raison ; celle qui a perdu un fichier s'ouvre.
    let e = open_copied(&copied, VariantRef::Variant(0)).expect_err("pas copiée");
    assert!(matches!(e, OpenError::NotCopied), "{e:?}");
    assert!(open_copied(&copied, VariantRef::Variant(1)).is_ok());
    let msgs = control(&copied);
    let absent: Vec<_> = msgs
        .iter()
        .filter(|m| m.id == "dash-rep-not-copied")
        .collect();
    assert_eq!(absent.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(absent[0].severity, Severity::Info);
    let lost: Vec<_> = msgs
        .iter()
        .filter(|m| m.id == "dash-segment-unreachable" || m.id == "dash-init-unreachable")
        .collect();
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0].severity, Severity::Error);
}

/// Init absent d'une Representation copiée : elle s'ouvre avec sa table et la cause, jamais « non
/// copiée ».
#[covers("NET.DL.03")]
#[test]
fn copied_rep_without_its_init_opens() {
    let e = env("dash_template_number", vec![]);
    let out = e.copy(&e.plan(&only(vec![rep(0, 1)])));
    std::fs::remove_file(e.host().join("init-1.m4s")).unwrap();
    let copied = open(&Location::File(out.manifest));
    let (rows, msgs) = open_copied(&copied, VariantRef::Variant(1)).expect("copiée");
    assert_eq!(rows, 6);
    assert!(msgs.iter().any(|m| m == "ott-segment-lost"), "{msgs:?}");
    // Un seul segment présent suffit.
    for n in 2..=6 {
        std::fs::remove_file(e.host().join(format!("seg-1-{n}.m4s"))).unwrap();
    }
    assert!(open_copied(&copied, VariantRef::Variant(1)).is_ok());
}

/// Adresses à plages (fichier unique et son index, `SegmentList`), fichiers refusés par le serveur
/// pendant la copie : ouvrir la Representation dit la vraie raison, avant toute lecture.
#[covers("NET.DL.03")]
#[test]
fn ranged_rep_not_copied_says_so() {
    let not_copied = |e: &Env, gone: &[&str], which| {
        for f in gone {
            std::fs::remove_file(e.fx.dir.path().join(f)).unwrap();
        }
        let out = e.copy(&e.plan(&ALL));
        assert!(!out.missing.is_empty());
        let copied = open(&Location::File(out.manifest));
        assert!(open_copied(&copied, VariantRef::Variant(1)).is_ok());
        let e = open_copied(&copied, which).expect_err("pas copiée");
        assert!(matches!(e, OpenError::NotCopied), "{which:?} : {e:?}");
    };
    let single = || env("dash_single_file", vec![]);
    not_copied(&single(), &["manifest-stream0.mp4"], VariantRef::Variant(0));
    not_copied(
        &single(),
        &["manifest-stream2.mp4"],
        VariantRef::Rendition(0),
    );
    let tpl = "<SegmentTemplate timescale=\"1000000\" duration=\"2000000\" initialization=\"init-$RepresentationID$.m4s\" media=\"seg-$RepresentationID$-$Number$.m4s\" startNumber=\"1\">\n\t\t\t\t</SegmentTemplate>";
    let list = "<SegmentList duration=\"2\"><Initialization sourceURL=\"init-0.m4s\" range=\"0-99\"/><SegmentURL media=\"seg-0-1.m4s\" mediaRange=\"0-999\"/></SegmentList>";
    let ranges = env("dash_template_number", vec![replace(tpl, list)]);
    let gone = ["init-0.m4s", "seg-0-1.m4s"];
    not_copied(&ranges, &gone, VariantRef::Variant(0));
}

/// Seule vidéo du MPD absente de la copie : jamais ouverte d'office ; perdue en partie seulement,
/// elle l'est encore.
#[covers("NET.DL.03", "DASH.VAR.04")]
#[test]
fn absent_video_is_not_opened_by_itself() {
    let e = env("dash_multiperiod", vec![]);
    let out = e.copy(&e.plan(&ALL));
    let at = Location::File(out.manifest);
    let m = open(&at);
    assert_eq!(m.auto_variant(), Some(VariantRef::Variant(0)));
    let d = m.dash().unwrap();
    let mut files: Vec<PathBuf> = Vec::new();
    for &r in &d.variant_reps {
        let segs = d.segments(r).unwrap();
        let init = segs.init().map(|(u, _)| u);
        files.extend(
            segs.iter()
                .map(|s| s.uri)
                .chain(init)
                .map(|u| u.to_file_path().unwrap()),
        );
    }
    files.sort();
    files.dedup();
    let last = files.pop().unwrap();
    for f in &files {
        std::fs::remove_file(f).unwrap();
    }
    assert_eq!(open(&at).auto_variant(), Some(VariantRef::Variant(0)));
    std::fs::remove_file(last).unwrap();
    let m = open(&at);
    assert_eq!(m.auto_variant(), None);
    let e = open_copied(&m, VariantRef::Variant(0)).expect_err("absente");
    assert!(matches!(e, OpenError::NotCopied), "{e:?}");
}

/// Modèle à requête variable, ou chemin à « & » : les adresses restent distantes, et le plan comme
/// le bilan le comptent.
#[covers("NET.DL.03")]
#[test]
fn reps_still_read_online_are_counted() {
    let media = "seg-$RepresentationID$-$Number$.m4s";
    for to in [
        "seg-$RepresentationID$-1.m4s?n=$Number$",
        "a&amp;b/seg-$RepresentationID$-$Number$.m4s",
    ] {
        let e = env("dash_template_number", vec![replace(media, to)]);
        let dir = e.fx.dir.path();
        std::fs::create_dir(dir.join("a&b")).unwrap();
        for n in 1..=6 {
            let name = format!("seg-0-{n}.m4s");
            std::fs::copy(dir.join(&name), dir.join("a&b").join(&name)).unwrap();
        }
        let p = e.plan(&ALL);
        assert_eq!(p.online, 1, "{to}");
        assert_eq!(e.copy(&p).online, 1, "{to}");
    }
}

/// Segment vide dans un chemin (`v//i.mp4`, forme réelle) : l'adresse reste distante, sans refus ;
/// rien n'est rangé sous un autre nom.
#[covers("NET.DL.03")]
#[test]
fn empty_path_segment_stays_remote() {
    let media = "seg-$RepresentationID$-$Number$.m4s";
    let e = env(
        "dash_template_number",
        vec![replace(media, "v//seg-$RepresentationID$-$Number$.m4s")],
    );
    let p = e.plan(&ALL);
    assert_eq!(p.online, 1);
    assert!(p.missing.is_empty(), "{:?}", p.missing);
    let out = e.copy(&p);
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    let text = std::fs::read_to_string(&out.manifest).unwrap();
    let want = format!("media=\"{}v//seg-", e.server.url("/"));
    assert!(text.contains(&want), "{text}");
    assert!(!text.contains(REFUSED_URI), "{text}");
}

/// Ce qui reste sur le serveur ne compte pas dans l'estimation (Tâche 17, mineur 2) : ni les
/// segments d'un modèle, ni un fichier entier.
#[covers("NET.DL.03")]
#[test]
fn estimate_counts_what_is_copied() {
    let media = "seg-$RepresentationID$-$Number$.m4s";
    let edits = vec![replace(media, "v//seg-$RepresentationID$-$Number$.m4s")];
    let e = env("dash_template_number", edits);
    // La 1re Representation (1 Mbit/s) reste en ligne ; les deux autres : 400 et 64 kbit/s.
    assert_eq!(e.plan(&ALL).estimate_bytes, 464_000 * 12 / 8);
    let edits = vec![replace("manifest-stream0.mp4", "v//manifest-stream0.mp4")];
    let e = env("dash_single_file", edits);
    let size = |n: u32| {
        let f = e.fx.dir.path().join(format!("manifest-stream{n}.mp4"));
        std::fs::metadata(f).unwrap().len()
    };
    assert_eq!(e.plan(&ALL).estimate_bytes, size(1) + size(2));
}

/// Un serveur muet aux `HEAD` ne fait pas échouer le plan (Tâche 17, mineur 4) : au bout d'un délai
/// court, les fichiers sans réponse sont estimés par leur débit.
#[covers("NET.DL.03")]
#[test]
fn silent_head_falls_back_to_the_declared_rate() {
    let e = env("dash_single_file", vec![]);
    let f = Fault::OnHead(Box::new(Fault::Stall));
    for n in 0..3 {
        let path = format!("/manifest-stream{n}.mp4");
        e.server.fault(&path, f.clone());
    }
    let start = Instant::now();
    assert_eq!(e.plan(&ALL).estimate_bytes, 1_464_000 * 12 / 8);
    assert!(
        start.elapsed() < Duration::from_secs(8),
        "{:?}",
        start.elapsed()
    );
}

/// Annulé pendant la lecture du MPD ou les `HEAD`, un plan rend `Cancelled` en moins de 500 ms.
#[covers("NET.DL.03")]
#[test]
fn plan_cancels_quickly() {
    let head = Fault::OnHead(Box::new(Fault::Stall));
    for (path, fault) in [
        ("/manifest.mpd", Fault::Stall),
        ("/manifest.mpd", Fault::StallAfter(100)),
        ("/manifest-stream1.mp4", head),
    ] {
        let e = env("dash_single_file", vec![]);
        e.server.fault(path, fault);
        let cancel = AtomicBool::new(false);
        let url = e.server.url("/manifest.mpd");
        let (r, waited) = std::thread::scope(|s| {
            let plan = s.spawn(|| plan_dash(&client(), &url, &ALL, &cancel));
            let deadline = Instant::now() + Duration::from_secs(10);
            while !e.server.requests().iter().any(|(_, p, _)| p == path) {
                assert!(Instant::now() < deadline, "{path} jamais demandé");
                std::thread::sleep(Duration::from_millis(5));
            }
            let start = Instant::now();
            cancel.store(true, Ordering::SeqCst);
            (plan.join().unwrap(), start.elapsed())
        });
        assert!(
            matches!(&r, Err(CopyError::Net(x)) if x.kind == NetErrorKind::Cancelled),
            "{path} : {r:?}"
        );
        assert!(waited < Duration::from_millis(500), "{path} : {waited:?}");
    }
}

/// MPD hostile : rien hors de la destination, l'adresse refusée est listée.
#[covers("NET.DL.03")]
#[test]
fn no_escape_from_destination() {
    let period = "<Period id=\"0\" start=\"PT0.0S\">";
    let cases = [
        vec![replace(
            period,
            &format!("{period}<BaseURL>../../../etc/</BaseURL>"),
        )],
        vec![
            replace("id=\"0\" mimeType", "id=\"..\" mimeType"),
            replace(
                "media=\"seg-$RepresentationID$-$Number$.m4s\"",
                "media=\"$RepresentationID$/s.m4s\"",
            ),
        ],
        vec![replace(
            period,
            &format!("{period}<BaseURL>file:///etc/</BaseURL>"),
        )],
    ];
    for edits in cases {
        let what = format!("{edits:?}");
        let e = env("dash_template_number", edits);
        let p = e.plan(&ALL);
        let out = e.copy(&p);
        assert!(
            out.missing
                .iter()
                .any(|m| m.reason == MissingReason::Refused),
            "{what}"
        );
        let text = std::fs::read_to_string(&out.manifest).unwrap();
        assert!(text.contains(REFUSED_URI), "{what}\n{text}");
        assert!(!text.contains("file:/"), "{text}");
        assert!(!e.gets().iter().any(|g| g.starts_with("/etc")), "{what}");
        let outside: Vec<_> = walk(e.out.path())
            .into_iter()
            .filter(|f| !f.starts_with("dest/127.0.0.1:"))
            .collect();
        assert!(outside.is_empty(), "{outside:?}");
    }
}

/// Segment absent listé, annulation qui garde les fichiers complets, reprise qui les saute.
#[covers("NET.DL.03")]
#[test]
fn missing_progress_cancel_resume() {
    let e = env("dash_template_number", vec![]);
    std::fs::remove_file(e.fx.dir.path().join("seg-0-4.m4s")).unwrap();
    let p = e.plan(&ALL);
    let cancel = AtomicBool::new(false);
    let r = run_copy(&client(), &p, &e.dest(), 1, &NO_LIMIT, &cancel, &|x| {
        if x.files_done >= 3 {
            cancel.store(true, Ordering::SeqCst);
        }
    });
    assert!(matches!(r, Err(CopyError::Net(x)) if x.kind == NetErrorKind::Cancelled));
    let kept = walk(&e.host());
    assert!(kept.len() >= 3, "{kept:?}");
    assert!(!kept.iter().any(|f| f.contains("manifest")), "{kept:?}");
    let part = |f: &String| f.contains(".part");
    assert!(!walk(&e.dest()).iter().any(part));
    let first = e.gets().len();
    let seen = std::sync::Mutex::new((0, 0));
    let out = run_copy(
        &client(),
        &p,
        &e.dest(),
        NET_CONNECTIONS,
        &NO_LIMIT,
        &AtomicBool::new(false),
        &|x| *seen.lock().unwrap() = (x.files_done, x.files_total),
    )
    .unwrap();
    assert_eq!(*seen.lock().unwrap(), (22, 22));
    // Tout sauf le MPD (déjà lu) et les fichiers complets.
    assert_eq!(e.gets().len() - first, 21 - kept.len());
    assert_eq!(out.missing.len(), 1);
    assert_eq!(out.missing[0].url, e.server.url("/seg-0-4.m4s"));
}

fn utf16(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().flat_map(u16::to_le_bytes);
    [0xFF, 0xFE].into_iter().chain(units).collect()
}

/// MPD UTF-16 ou ISO-8859-1 : la copie est en UTF-8 et le déclare, mêmes lignes ; elle se rouvre, et
/// l'original reste intact.
#[covers("NET.DL.03")]
#[test]
fn other_encodings_declare_what_they_are() {
    let served = |name: &str| {
        let f = ma_testkit::corpus_file("dash_template_number");
        std::fs::read_to_string(f)
            .unwrap()
            .replace("encoding=\"utf-8\"", name)
            .replace("<ProgramInformation>", "<ProgramInformation><!-- é -->")
    };
    let latin = |t: &str| -> Vec<u8> { t.chars().map(|c| u8::try_from(c).unwrap()).collect() };
    let cases = [
        utf16(&served("encoding=\"UTF-16\"")),
        utf16(&served("")),
        latin(&served("encoding='ISO-8859-1'")),
    ];
    for bytes in cases {
        let e = env("dash_template_number", vec![]);
        std::fs::write(&e.fx.mpd, &bytes).unwrap();
        let p = e.plan(&ALL);
        assert!(p.manifest_rewritten());
        let out = e.copy(&p);
        let text = std::fs::read_to_string(&out.manifest).expect("UTF-8");
        let head = text.lines().next().unwrap().to_ascii_lowercase();
        assert!(!head.contains("16") && !head.contains("8859"), "{head}");
        assert!(text.contains("<!-- é -->"));
        let original = ma_dash::decode(&bytes).unwrap().into_owned();
        assert_eq!(text.lines().count(), original.lines().count());
        assert_eq!(
            std::fs::read(e.host().join("manifest.mpd.orig")).unwrap(),
            bytes
        );
        let m = open(&Location::File(out.manifest));
        assert_eq!(m.variants.len(), 2);
        assert_eq!(m.original_text("master"), Some(original));
    }
}

/// Dossier que des lecteurs liraient autrement : refusé avec sa cause, dès le plan pour l'adresse,
/// avant tout lancement pour la destination.
#[covers("NET.DL.03")]
#[test]
fn ambiguous_location_is_refused_early() {
    let e = env("dash_template_number", vec![]);
    let bad = e.fx.dir.path().join("a#b");
    std::fs::create_dir(&bad).unwrap();
    std::fs::copy(&e.fx.mpd, bad.join("m.mpd")).unwrap();
    let url = e.server.url("/a%23b/m.mpd");
    let r = plan_dash(&client(), &url, &ALL, &AtomicBool::new(false));
    assert!(matches!(
        r,
        Err(CopyError::Location { cause: LocationCause::Character('#'), destination: false, url: u }) if u.0 == url
    ));
    assert!(e.gets().is_empty());
    let p = e.plan(&ALL);
    let dest = e.out.path().join("Quoi ?");
    std::fs::create_dir(&dest).unwrap();
    assert!(matches!(
        check_plan_location(&p, &dest),
        Err(CopyError::Location {
            cause: LocationCause::Character('?'),
            destination: true,
            ..
        })
    ));
    assert!(check_plan_location(&p, &e.dest()).is_ok());
}

/// Bornes du plan, et ressource qui n'est pas un MPD.
#[covers("NET.DL.03")]
#[test]
fn plan_is_bounded_and_typed() {
    let e = env("dash_template_number", vec![]);
    let plan = |limits: &PlanLimits| {
        let url = e.server.url("/manifest.mpd");
        plan_dash_with(&client(), &url, &ALL, &AtomicBool::new(false), limits)
    };
    let segments = PlanLimits {
        segments: 17,
        ..PlanLimits::default()
    };
    assert!(matches!(
        plan(&segments),
        Err(CopyError::ManifestBudget {
            cause: BudgetCause::Segments,
            ..
        })
    ));
    // Trois Representations : deux de trop pour une, même sans en choisir aucune.
    let count = |representations: usize| {
        let limits = PlanLimits {
            representations,
            ..PlanLimits::default()
        };
        let none = only(Vec::new());
        let url = e.server.url("/manifest.mpd");
        plan_dash_with(&client(), &url, &none, &AtomicBool::new(false), &limits)
    };
    assert_eq!(PlanLimits::default().representations, 10_000);
    assert!(count(3).is_ok());
    let over = count(2).unwrap_err();
    assert!(!over.fewer_variants_help());
    assert!(matches!(
        over,
        CopyError::ManifestBudget {
            cause: BudgetCause::Representations,
            ..
        }
    ));
    let text = PlanLimits {
        text_bytes: 100,
        ..PlanLimits::default()
    };
    assert!(matches!(
        plan(&text),
        Err(CopyError::ManifestBudget {
            cause: BudgetCause::Text,
            ..
        })
    ));
    std::fs::write(&e.fx.mpd, "#EXTM3U\n").unwrap();
    assert!(matches!(e.try_plan(&ALL), Err(CopyError::Net(x)) if x.kind == NetErrorKind::Protocol));
}

/// Annulée pendant le décompte de la place, la copie est annulée : jamais « place insuffisante ».
#[covers("NET.DL.03")]
#[test]
fn cancel_while_counting_space_is_a_cancellation() {
    /// Accorde de quoi commencer un fichier ; annulée pendant la mesure suivante.
    struct Counting<'a>(&'a AtomicBool);
    impl CopyBudget for Counting<'_> {
        fn allow(&self, written: u64, want: u64) -> u64 {
            if written == 0 {
                return want + DISK_BLOCK;
            }
            self.0.store(true, Ordering::SeqCst);
            0
        }
        fn ceiling(&self) -> u64 {
            NO_LIMIT
        }
    }
    let e = env("dash_template_number", vec![]);
    let p = e.plan(&ALL);
    for connections in [1, NET_CONNECTIONS] {
        let cancel = AtomicBool::new(false);
        let budget = Counting(&cancel);
        let r = run_copy(
            &client(),
            &p,
            &e.dest(),
            connections,
            &budget,
            &cancel,
            &|_| {},
        );
        assert!(
            matches!(&r, Err(CopyError::Net(x)) if x.kind == NetErrorKind::Cancelled),
            "{r:?}"
        );
    }
}

/// Un partiel qu'un second descripteur ne peut pas lire (sur SMB, le verrou est obligatoire ; ici,
/// droits retirés) est jugé quand même : un manifeste servi comme segment reste refusé (Tâche 17,
/// tour 2).
#[covers("NET.DL.03")]
#[test]
fn body_is_judged_through_the_locked_descriptor() {
    struct Unreadable;
    impl CopyBudget for Unreadable {
        fn allow(&self, written: u64, want: u64) -> u64 {
            written + want
        }
        fn ceiling(&self) -> u64 {
            NO_LIMIT
        }
        fn opened(&self, part: &Path, _file: &std::fs::File) {
            let none = std::fs::Permissions::from_mode(0o000);
            std::fs::set_permissions(part, none).unwrap();
            assert!(
                std::fs::File::open(part).is_err(),
                "test sans effet en root"
            );
        }
    }
    let e = env("dash_template_number", vec![]);
    let p = e.plan(&ALL);
    std::fs::write(e.fx.dir.path().join("seg-0-2.m4s"), "#EXTM3U\n").unwrap();
    let cancel = AtomicBool::new(false);
    let out = run_copy(&client(), &p, &e.dest(), 1, &Unreadable, &cancel, &|_| {}).unwrap();
    let missing: Vec<_> = out
        .missing
        .iter()
        .map(|m| (m.url.path(), &m.reason))
        .collect();
    assert_eq!(missing, [("/seg-0-2.m4s", &MissingReason::NotMedia)]);
}

/// Le verrou d'un fichier partiel tient jusqu'à son nom final, corps reçu compris (Tâche 17,
/// Important 1) : pris à chaque demande de place, dont celle de ses dossiers, juste avant le nom.
#[covers("NET.DL.03")]
#[test]
fn partial_stays_locked_until_named() {
    #[derive(Default)]
    struct Probe {
        parts: Mutex<Vec<PathBuf>>,
        whole: AtomicBool,
        free: AtomicBool,
    }
    impl CopyBudget for Probe {
        fn allow(&self, written: u64, want: u64) -> u64 {
            for p in self.parts.lock().unwrap().iter() {
                let Ok(f) = std::fs::File::options().read(true).write(true).open(p) else {
                    continue;
                };
                if f.metadata().unwrap().len() > 0 {
                    self.whole.store(true, Ordering::SeqCst);
                }
                if f.try_lock().is_ok() {
                    self.free.store(true, Ordering::SeqCst);
                }
            }
            written + want
        }
        fn ceiling(&self) -> u64 {
            NO_LIMIT
        }
        fn opened(&self, part: &Path, _file: &std::fs::File) {
            self.parts.lock().unwrap().push(part.to_owned());
        }
    }
    let e = env("dash_template_number", vec![]);
    let (p, budget) = (e.plan(&ALL), Probe::default());
    let cancel = AtomicBool::new(false);
    let out = run_copy(&client(), &p, &e.dest(), 1, &budget, &cancel, &|_| {}).unwrap();
    assert!(out.missing.is_empty());
    assert!(
        budget.whole.load(Ordering::SeqCst),
        "aucun partiel écrit vu"
    );
    assert!(!budget.free.load(Ordering::SeqCst), "partiel sans verrou");
}

/// Revue de sécurité : comme en HLS, un sous-dossier de la copie devenu un lien vers l'extérieur ne
/// fait ni écrire, ni remplacer, ni supprimer un fichier hors de la destination.
#[covers("NET.DL.03")]
#[test]
fn linked_subfolder_is_never_written_through() {
    let e = env(
        "dash_template_number",
        vec![replace("media=\"", "media=\"v/")],
    );
    let served = e.fx.dir.path();
    std::fs::create_dir(served.join("v")).unwrap();
    for f in walk(served).iter().filter(|f| f.starts_with("seg-0-")) {
        std::fs::rename(served.join(f), served.join("v").join(f)).unwrap();
    }
    let p = e.plan(&ALL);
    let first = e.copy(&p);
    assert!(first.missing.is_empty(), "{:?}", first.missing.first());
    let real = e.out.path().join("dehors");
    std::fs::rename(e.host().join("v"), &real).unwrap();
    let files = walk(&real);
    assert!(files.len() > 2, "{files:?}");
    for f in &files {
        std::fs::write(real.join(f), b"temoin").unwrap();
    }
    std::os::unix::fs::symlink(&real, e.host().join("v")).unwrap();
    for f in &files[..2] {
        e.server
            .fault(&format!("/v/{f}"), Fault::OnGet(Box::new(Fault::NotFound)));
    }
    let out = e.copy(&p);
    assert_eq!(walk(&real), files);
    for f in &files {
        assert_eq!(std::fs::read(real.join(f)).unwrap(), b"temoin", "{f}");
    }
    let link = MissingReason::Link {
        path: e.host().join("v"),
        outside: true,
    };
    let linked = out.missing.iter().filter(|m| m.reason == link).count();
    // La vraie raison seulement, une fois par ressource.
    assert_eq!(
        (linked, out.missing.len()),
        (files.len(), files.len()),
        "{:?}",
        out.missing
    );
    let text = std::fs::read_to_string(&out.manifest).unwrap();
    assert!(!text.contains("media=\"v/"), "{text}");
    // Dossier de l'hôte lui-même : échec, rien d'écrit.
    let moved = e.out.path().join("hote");
    std::fs::rename(e.host(), &moved).unwrap();
    std::fs::write(moved.join("manifest.mpd"), b"temoin").unwrap();
    let before = walk(&moved);
    std::os::unix::fs::symlink(&moved, e.host()).unwrap();
    let r = run_copy(
        &client(),
        &p,
        &e.dest(),
        NET_CONNECTIONS,
        &NO_LIMIT,
        &AtomicBool::new(false),
        &|_| {},
    );
    assert!(
        matches!(&r, Err(CopyError::Link { path, outside: true }) if *path == e.host()),
        "{r:?}"
    );
    assert_eq!(walk(&moved), before);
    assert_eq!(
        std::fs::read(moved.join("manifest.mpd")).unwrap(),
        b"temoin"
    );
}

/// Relecture du lot 1 (I2) : un seul segment laissé en place rend inutilisable le modèle d'adresses de
/// sa Representation ; le bilan nomme le segment **et** le modèle, avec la vraie raison.
#[covers("NET.DL.03")]
#[test]
fn occupied_segment_reports_its_unusable_template() {
    let e = env("dash_template_number", vec![]);
    let p = e.plan(&ALL);
    let path = e.host().join("seg-0-2.m4s");
    std::fs::create_dir_all(e.host()).unwrap();
    std::fs::write(&path, b"temoin").unwrap();
    for _ in 0..2 {
        let out = e.copy(&p);
        assert_eq!(std::fs::read(&path).unwrap(), b"temoin");
        let occupied = MissingReason::Occupied { path: path.clone() };
        let named = |end: &str| {
            let mut m = out.missing.iter();
            m.any(|m| m.reason == occupied && m.url.path().ends_with(end))
        };
        assert!(named("/seg-0-2.m4s"), "{:?}", out.missing);
        assert!(named("-$Number$.m4s"), "{:?}", out.missing);
    }
}
