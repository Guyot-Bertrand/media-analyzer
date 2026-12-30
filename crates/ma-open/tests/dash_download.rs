//! Copie locale d'un contenu DASH (`ma_open::ott::copy::plan_dash`, M8d, `NET.DL.03`) contre le
//! serveur de test local, sur les MPD du corpus. Aucune requête ne sort de la machine ; chaque
//! copie est écrite dans un dossier temporaire supprimé à la fin.

#![allow(clippy::assert_is_empty)]

#[path = "common/copying.rs"]
mod copying;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use copying::{
    NO_LIMIT, again, client, copy, copy_with, fresh, only_folder, opened, received, table, walk,
};
use ma_core::{Family, Message, Severity};
use ma_dash::{ContentKind, RepRef};
use ma_net::NetErrorKind;
use ma_open::ott::copy::names::Names;
use ma_open::ott::copy::{
    BudgetCause, CopyBudget, CopyError, CopyKind, CopyOutcome, CopyPlan, CopyTarget, DISK_BLOCK,
    DashCopyChoice, MissingReason, PlanLimits, REFUSED_URI, plan_dash, plan_dash_with,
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

const ALL: DashCopyChoice = DashCopyChoice {
    reps: None,
    audio: true,
    text: true,
    images: true,
};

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

/// Copie ouverte, et son résolveur.
type Opened = (Arc<OttManifest>, Arc<dyn Resolver>);

fn open(manifest: &Path) -> Opened {
    opened(manifest).expect("copie ouverte")
}

/// Segments de la table et messages de `which`, ouvert dans la copie `m`.
fn open_copied((m, r): &Opened, which: VariantRef) -> Result<(u32, Vec<String>), OpenError> {
    let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
    let store = ws.create_store(ma_store::StoreOptions::default()).unwrap();
    // Fenêtre d'un direct : celle de l'heure de la copie, comme le moteur.
    let indexes = DashIndexes::default();
    if let Some(at) = m.local_copy.as_ref().and_then(|c| c.at) {
        indexes.live_time(&At(at));
    }
    let input = VariantInput {
        resolver: Arc::clone(r),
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
    dest: tempfile::TempDir,
}

fn env(source: &str, edits: Vec<MpdEdit>) -> Env {
    let mut spec = DashSpec::new(source);
    spec.edits = edits;
    let fx = DashFixture::build(&spec);
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let dest = tempfile::tempdir().unwrap();
    Env { server, fx, dest }
}

impl Env {
    fn try_plan(&self, choice: &DashCopyChoice) -> Result<CopyPlan, CopyError> {
        self.plan_with(choice, &PlanLimits::default())
    }

    fn plan_with(
        &self,
        choice: &DashCopyChoice,
        limits: &PlanLimits,
    ) -> Result<CopyPlan, CopyError> {
        let (url, no) = (self.server.url("/manifest.mpd"), AtomicBool::new(false));
        plan_dash_with(&client(), &url, choice, Names::new(), &no, limits)
    }

    fn plan(&self, choice: &DashCopyChoice) -> CopyPlan {
        self.try_plan(choice).expect("plan")
    }

    fn copy(&self, plan: &CopyPlan) -> CopyOutcome {
        copy(plan, self.dest.path())
    }

    /// Ces fichiers ne sont plus servis.
    fn gone(&self, files: &[&str]) {
        for f in files {
            std::fs::remove_file(self.fx.dir.path().join(f)).unwrap();
        }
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

/// Le manifeste, chez le serveur.
fn online(e: &Env) -> Arc<OttManifest> {
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        Arc::new(client()),
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    ));
    let at = Location::Url(e.server.url("/manifest.mpd"));
    open_dash_manifest(&at, &resolver, &AtomicBool::new(false)).expect("ouverture")
}

/// Contrôle d'une copie.
fn control((m, r): &Opened) -> Vec<Message> {
    let mut out = Vec::new();
    DashControl::run(
        m,
        &ControlOptions::default(),
        &DashIndexes::default(),
        r,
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

/// Toutes les Representations : un dossier chacune, fichiers identiques octet pour octet, original
/// gardé, copie qui s'ouvre hors ligne et donne le même arbre.
#[covers("NET.DL.03")]
#[test]
fn copy_template_and_open() {
    let e = env("dash_template_number", vec![]);
    let p = e.plan(&ALL);
    assert_eq!(p.reps.len(), 3);
    assert!(p.reps.iter().all(|r| r.chosen));
    assert!(p.variants.is_empty());
    assert!(!p.live && p.missing.is_empty());
    assert_eq!((p.online, p.xlinks), (0, 0));
    let out = e.copy(&p);
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    assert_eq!((out.online, out.live), (0, false));
    assert_eq!(out.manifest, out.folder.join("manifest.mpd"));
    let kept = std::fs::read(out.folder.join("origine/manifest.mpd")).unwrap();
    assert_eq!(kept, e.served());
    let mut want: Vec<String> = Vec::new();
    for (rep, dir) in ["v1", "v2", "a1"].iter().enumerate() {
        want.push(format!("{dir}/init.mp4"));
        let served = |f: String| std::fs::read(e.fx.dir.path().join(f)).unwrap();
        let local = |f: &str| std::fs::read(out.folder.join(f)).unwrap();
        assert_eq!(
            local(want.last().unwrap()),
            served(format!("init-{rep}.m4s"))
        );
        for n in 1..=6 {
            want.push(format!("{dir}/seg-{n:05}.m4s"));
            let bytes = served(format!("seg-{rep}-{n}.m4s"));
            assert_eq!(local(want.last().unwrap()), bytes);
        }
    }
    want.sort();
    assert_eq!(received(&out.folder), want);

    let remote = online(&e);
    let before = e.server.requests().len();
    let local = open(&out.manifest);
    let tree = |m: &OttManifest| {
        let v = |x: &ma_open::ott::OttVariant| (x.bandwidth, x.resolution);
        (
            m.variants.iter().map(v).collect::<Vec<_>>(),
            m.renditions.len(),
        )
    };
    assert_eq!(tree(&local.0), tree(&remote));
    let msgs = local.0.finding_messages();
    let copy = msgs.iter().find(|m| m.id == "ott-local-copy").unwrap();
    assert_eq!(copy.family, Family::Dash);
    assert!(!ids(&control(&local)).contains(&"dash-segment-unreachable"));
    assert_eq!(e.server.requests().len(), before, "copie lue hors ligne");
}

/// `BaseURL` absolue vers un second hôte : tout en vient, et le MPD réécrit, de mêmes lignes, n'en
/// dit plus rien.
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
    let out = e.copy(&p);
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    let text = std::fs::read_to_string(&out.manifest).unwrap();
    let served = String::from_utf8(e.served()).unwrap();
    assert!(!text.contains("127.0.0.1"), "{text}");
    assert_eq!(text.lines().count(), served.lines().count());
    assert_eq!(e.gets(), ["/manifest.mpd"]);
    assert_eq!(cdn.requests().len(), 21);
    assert_eq!(received(&out.folder).len(), 21);
    let (m, _) = open(&out.manifest);
    assert_eq!(m.variants.len(), 2);
}

/// `SegmentBase` : chaque fichier téléchargé une fois, entier ; estimation tirée du
/// `Content-Length`.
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
    let out = e.copy(&p);
    assert!(out.missing.is_empty());
    let sizes = received(&out.folder);
    let sizes = sizes
        .iter()
        .map(|f| std::fs::metadata(out.folder.join(f)).unwrap().len());
    assert_eq!(sizes.sum::<u64>(), p.estimate_bytes);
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
    let (m, _) = open(&out.manifest);
    let msgs = m.finding_messages();
    let x = msgs.iter().find(|m| m.id == "dash-xlink-unresolved");
    assert_eq!(x.map(|m| m.severity), Some(Severity::Info));

    let e = env("dash_dynamic", vec![]);
    let p = e.plan(&ALL);
    assert!(p.live);
    let out = e.copy(&p);
    assert!(out.live);
    assert!(table(&out.folder).head.live);
    let (m, _) = open(&out.manifest);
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
    let at = p.at.expect("heure");
    let (m, _) = open(&out.manifest);
    let kept = m.local_copy.as_ref().and_then(|c| c.at).expect("gardée");
    // Écrite à la milliseconde au plus près.
    assert!((kept.unix_ns - at.unix_ns).abs() < 1_000_000_000);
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
        e.gone(&["init-0.m4s"]);
        let out = e.copy(&e.plan(&only(vec![rep(0, 0)])));
        assert_eq!(out.missing.len(), 1, "{:?}", out.missing);
        let m = open(&out.manifest);
        assert_eq!(
            m.0.auto_variant(),
            Some(VariantRef::Variant(0)),
            "{template}"
        );
        let (rows, msgs) = open_copied(&m, VariantRef::Variant(0)).expect("copiée");
        assert!((1..=3).contains(&rows), "{rows} : {template}");
        assert!(msgs.iter().any(|m| m == "ott-segment-lost"), "{msgs:?}");
    }
}

/// Copie d'un direct, modèle partagé : la Representation non copiée le dit.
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
        let m = open(&out.manifest);
        assert!(open_copied(&m, VariantRef::Variant(1)).is_ok());
        let err = open_copied(&m, VariantRef::Variant(0)).expect_err("pas copiée");
        assert!(matches!(err, OpenError::NotCopied), "{err:?} : {template}");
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
    // Son dossier garde son rang.
    let media = received(&out.folder);
    assert_eq!(media.len(), 1 + 6, "{media:?}");
    assert!(media.iter().all(|f| f.starts_with("v2/")), "{media:?}");
    assert!(out.missing.is_empty());
    choice.audio = true;
    assert_eq!(e.plan(&choice).estimate_bytes, 464_000 * 12 / 8);
}

/// Couche dépendante choisie sans sa base : la base est copiée aussi, et dite choisie ; le MPD réécrit
/// garde leur lien. Base non copiable : la couche ne l'est pas non plus.
#[covers("NET.DL.03", "COPY.PLAY.01")]
#[test]
fn a_dependent_layer_brings_its_base() {
    let layer = || {
        let from = "<Representation id=\"1\"";
        replace(from, &format!("{from} dependencyId=\"0\""))
    };
    let e = env("dash_template_number", vec![layer()]);
    let p = e.plan(&only(vec![rep(0, 1)]));
    let chosen: Vec<bool> = p.reps.iter().map(|r| r.chosen).collect();
    assert_eq!(chosen, [true, true, false]);
    let both = e.plan(&only(vec![rep(0, 0), rep(0, 1)]));
    assert_eq!(p.choice, both.choice);
    let out = e.copy(&p);
    assert!(out.missing.is_empty());
    assert_eq!(received(&out.folder).len(), 2 * (1 + 6));
    let text = std::fs::read_to_string(&out.manifest).unwrap();
    assert!(text.contains("dependencyId=\"0\""), "{text}");
    // La base seule ne demande rien.
    let p = e.plan(&only(vec![rep(0, 0)]));
    assert!(!p.reps[1].chosen);

    let media = "seg-$RepresentationID$-$Number$.m4s";
    let base = replace(media, &format!("file:///v/{media}"));
    let e = env("dash_template_number", vec![layer(), base]);
    let p = e.plan(&only(vec![rep(0, 1)]));
    let why: Vec<_> = p.missing.iter().map(|m| &m.reason).collect();
    assert!(why.contains(&&MissingReason::Uncopiable), "{why:?}");
    assert!(p.items.is_empty(), "{}", p.items.len());
    // Rien n'est copié : le MPD reste entier, sans nommer un fichier qui n'existera pas.
    let out = e.copy(&p);
    assert!(received(&out.folder).is_empty());
    let text = std::fs::read_to_string(&out.manifest).unwrap();
    for u in ma_dash::mpd_uris(&text).unwrap() {
        let v = ma_dash::uri_value(&text[u.range.clone()], u.attr.is_some()).unwrap();
        let away = v.starts_with("http://") || v.starts_with(REFUSED_URI);
        assert!(away || v == "./", "{v}\n{text}");
    }
    assert!(text.contains(REFUSED_URI), "{text}");
}

/// MPD à BOM, indenté, copié en partie : le MPD réécrit se lit et ne cite que la copie.
#[covers("NET.DL.03", "COPY.PLAY.01")]
#[test]
fn a_partial_copy_of_a_marked_mpd_opens() {
    let e = env("dash_template_number", vec![]);
    let marked = [&b"\xef\xbb\xbf"[..], &e.served()].concat();
    std::fs::write(&e.fx.mpd, marked).unwrap();
    let out = e.copy(&e.plan(&only(vec![rep(0, 1)])));
    assert!(out.missing.is_empty());
    let text = std::fs::read_to_string(&out.manifest).unwrap();
    let base = ma_dash::Url::parse("http://h.test/m.mpd").unwrap();
    let (m, _) = ma_dash::parse_str(&text, &base).unwrap();
    let sets = &m.periods[0].adaptation_sets;
    assert_eq!((sets.len(), sets[0].representations.len()), (1, 1));
    assert_eq!(sets[0].representations[0].id.as_deref(), Some("1"));
    open(&out.manifest);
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
    e.gone(&["seg-1-3.m4s"]);
    let out = e.copy(&e.plan(&choice));
    assert_eq!(out.missing.len(), 1, "{:?}", out.missing);
    let copied = open(&out.manifest);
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
    // Un seul segment présent suffit.
    let but_one: Vec<String> = (2..=6).map(|n| format!("seg-1-{n}.m4s")).collect();
    for lost in [&[][..], &but_one] {
        let e = env("dash_template_number", vec![]);
        e.gone(&["init-1.m4s"]);
        e.gone(&lost.iter().map(String::as_str).collect::<Vec<_>>());
        let out = e.copy(&e.plan(&only(vec![rep(0, 1)])));
        assert_eq!(out.missing.len(), 1 + lost.len());
        let copied = open(&out.manifest);
        let (rows, msgs) = open_copied(&copied, VariantRef::Variant(1)).expect("copiée");
        assert_eq!(rows, 6);
        assert!(msgs.iter().any(|m| m == "ott-segment-lost"), "{msgs:?}");
    }
}

/// La cause du serveur (404), gardée par la table.
fn lost(e: &OpenError) -> bool {
    let gone = NetErrorKind::Status(404);
    matches!(e, OpenError::Io(ma_io::IoError::Net { kind, .. }) if *kind == gone)
}

/// Adresses à plages (fichier unique et son index, `SegmentList`), fichiers refusés par le serveur
/// pendant la copie : ouvrir la Representation dit la vraie raison, celle du serveur ; non choisie,
/// elle est « non copiée ».
#[covers("NET.DL.03")]
#[test]
fn ranged_rep_not_copied_says_so() {
    let not_copied = |e: &Env, gone: &[&str], which| {
        let second = e.copy(&e.plan(&only(vec![rep(0, 1)])));
        let second = open(&second.manifest);
        assert!(open_copied(&second, VariantRef::Variant(1)).is_ok());
        let err = open_copied(&second, which).expect_err("non choisie");
        assert!(matches!(err, OpenError::NotCopied), "{which:?} : {err:?}");

        e.gone(gone);
        let out = e.copy(&e.plan(&ALL));
        assert!(!out.missing.is_empty());
        let copied = open(&out.manifest);
        assert!(open_copied(&copied, VariantRef::Variant(1)).is_ok());
        let err = open_copied(&copied, which).expect_err("absente");
        assert!(lost(&err), "{which:?} : {err:?}");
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

/// Seule vidéo du MPD hors du choix : jamais ouverte d'office. Choisie, mais perdue en partie ou en
/// entier par le serveur : comme en ligne, chaque segment perdu est dit.
#[covers("NET.DL.03", "DASH.VAR.04")]
#[test]
fn absent_video_is_not_opened_by_itself() {
    // Fichiers de la seule vidéo, dans l'ordre de leurs noms.
    let files = |e: &Env| -> Vec<PathBuf> {
        let m = online(e);
        let d = m.dash().unwrap();
        let mut files: Vec<PathBuf> = Vec::new();
        for &r in &d.variant_reps {
            let segs = d.segments(r).unwrap();
            let all = segs.iter().map(|s| s.uri).chain(segs.init().map(|i| i.0));
            let local = |u: url::Url| e.fx.dir.path().join(u.path().trim_start_matches('/'));
            files.extend(all.map(local));
        }
        files.sort();
        files.dedup();
        files
    };
    for left in [1, 0] {
        let e = env("dash_multiperiod", vec![]);
        let files = files(&e);
        for f in &files[..files.len() - left] {
            std::fs::remove_file(f).unwrap();
        }
        let out = e.copy(&e.plan(&ALL));
        assert_eq!(out.missing.len(), files.len() - left);
        let m = open(&out.manifest);
        assert_eq!(m.0.auto_variant(), online(&e).auto_variant());
        assert_eq!(m.0.auto_variant(), Some(VariantRef::Variant(0)));
        if left == 0 {
            let (rows, msgs) = open_copied(&m, VariantRef::Variant(0)).expect("sa table");
            let lost = msgs.iter().filter(|m| *m == "ott-segment-lost").count();
            assert_eq!(lost, rows as usize, "{msgs:?}");
        }
    }
    let e = env("dash_multiperiod", vec![]);
    let out = e.copy(&e.plan(&only(Vec::new())));
    let m = open(&out.manifest);
    assert_eq!(m.0.auto_variant(), None);
    let e = open_copied(&m, VariantRef::Variant(0)).expect_err("non choisie");
    assert!(matches!(e, OpenError::NotCopied), "{e:?}");
}

/// Modèle à requête variable, chemin à « & », segment vide dans un chemin (`v//i.mp4`, forme
/// réelle) : les noms fabriqués les copient comme les autres.
#[covers("NET.DL.03")]
#[test]
fn unusual_addresses_are_copied_too() {
    let media = "seg-$RepresentationID$-$Number$.m4s";
    for (to, files) in [
        ("seg-$RepresentationID$-1.m4s?n=$Number$", 6),
        ("a&amp;b/seg-$RepresentationID$-$Number$.m4s", 6),
        ("v//seg-$RepresentationID$-$Number$.m4s", 6),
    ] {
        let e = env("dash_template_number", vec![replace(media, to)]);
        let dir = e.fx.dir.path();
        for sub in ["a&b", "v"] {
            std::fs::create_dir(dir.join(sub)).unwrap();
            for n in 1..=6 {
                let name = format!("seg-0-{n}.m4s");
                std::fs::copy(dir.join(&name), dir.join(sub).join(&name)).unwrap();
            }
        }
        let p = e.plan(&ALL);
        assert_eq!(p.online, 0, "{to}");
        assert!(p.missing.is_empty(), "{to} : {:?}", p.missing);
        let out = e.copy(&p);
        assert!(out.missing.is_empty(), "{to} : {:?}", out.missing);
        let first = received(&out.folder);
        let first = first.iter().filter(|f| f.starts_with("v1/seg-"));
        assert_eq!(first.count(), files, "{to}");
        let text = std::fs::read_to_string(&out.manifest).unwrap();
        assert!(!text.contains(REFUSED_URI), "{text}");
        assert!(!text.contains("127.0.0.1"), "{text}");
    }
}

/// Ce qui n'est pas copié ne compte pas dans l'estimation (Tâche 17, mineur 2) : ni les
/// segments d'un modèle, ni un fichier entier.
#[covers("NET.DL.03")]
#[test]
fn estimate_counts_what_is_copied() {
    let media = "seg-$RepresentationID$-$Number$.m4s";
    let edits = vec![replace(
        media,
        "file:///v/seg-$RepresentationID$-$Number$.m4s",
    )];
    let e = env("dash_template_number", edits);
    // La 1re Representation (1 Mbit/s) est refusée ; les deux autres : 400 et 64 kbit/s.
    assert_eq!(e.plan(&ALL).estimate_bytes, 464_000 * 12 / 8);
    let edits = vec![replace(
        "manifest-stream0.mp4",
        "file:///v/manifest-stream0.mp4",
    )];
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
            let plan = s.spawn(|| plan_dash(&client(), &url, &ALL, Names::new(), &cancel));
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

/// MPD hostile : rien hors de la destination, chaque adresse absente est listée avec sa raison.
#[covers("NET.DL.03")]
#[test]
fn no_escape_from_destination() {
    let period = "<Period id=\"0\" start=\"PT0.0S\">";
    let gone = MissingReason::Unreachable(NetErrorKind::Status(404));
    let cases = [
        // `..` s'arrête à la racine du serveur : adresse ordinaire, absente.
        (
            vec![replace(
                period,
                &format!("{period}<BaseURL>../../../etc/</BaseURL>"),
            )],
            gone,
        ),
        (
            vec![
                replace("id=\"0\" mimeType", "id=\"..\" mimeType"),
                replace(
                    "media=\"seg-$RepresentationID$-$Number$.m4s\"",
                    "media=\"$RepresentationID$/s.m4s\"",
                ),
            ],
            // Adresses incalculables.
            MissingReason::Uncopiable,
        ),
        (
            vec![replace(
                period,
                &format!("{period}<BaseURL>file:///etc/</BaseURL>"),
            )],
            MissingReason::Refused,
        ),
    ];
    for (edits, reason) in cases {
        let what = format!("{edits:?}");
        let e = env("dash_template_number", edits);
        let around = tempfile::tempdir().unwrap();
        let dest = around.path().join("dest");
        std::fs::create_dir(&dest).unwrap();
        let out = copy(&e.plan(&ALL), &dest);
        assert!(!out.missing.is_empty(), "{what}");
        assert!(
            out.missing.iter().all(|m| m.reason == reason),
            "{what}\n{:?}",
            out.missing
        );
        let text = std::fs::read_to_string(&out.manifest).unwrap();
        let addresses = text.replace("id=\"..\"", "");
        assert!(!addresses.contains("file:/"), "{text}");
        assert!(!addresses.contains(".."), "{text}");
        // Non copiable, elle est retirée ; rien de copié : tout reste, sans aucune adresse.
        let refused = reason == MissingReason::Refused;
        assert_eq!(text.contains(REFUSED_URI), refused, "{what}\n{text}");
        let inside = format!("dest/{}/", out.folder.file_name().unwrap().display());
        let all = walk(around.path());
        assert!(all.iter().all(|f| f.starts_with(&inside)), "{all:?}");
    }
}

/// Segment absent listé, annulation qui garde les fichiers complets, reprise qui les saute.
#[covers("NET.DL.03")]
#[test]
fn missing_progress_cancel_resume() {
    let e = env("dash_template_number", vec![]);
    e.gone(&["seg-0-4.m4s"]);
    let p = e.plan(&ALL);
    let cancel = AtomicBool::new(false);
    let (dest, new) = (e.dest.path(), fresh(&p.origin));
    let r = copy_with(&p, dest, &new, 1, &NO_LIMIT, &cancel, &|x| {
        if x.files_done >= 3 {
            cancel.store(true, Ordering::SeqCst);
        }
    });
    assert!(matches!(r, Err(CopyError::Net(x)) if x.kind == NetErrorKind::Cancelled));
    let folder = only_folder(dest);
    let kept = received(&folder);
    assert!(kept.len() >= 3, "{kept:?}");
    assert!(!folder.join("manifest.mpd").exists());
    assert!(!table(&folder).head.done);
    assert!(!walk(&folder).iter().any(|f| f.contains(".part")));
    let first = e.gets().len();
    let seen = Mutex::new((0, 0));
    let (old, no) = (CopyTarget::Existing(folder.clone()), AtomicBool::new(false));
    let out = copy_with(&p, dest, &old, NET_CONNECTIONS, &NO_LIMIT, &no, &|x| {
        *seen.lock().unwrap() = (x.files_done, x.files_total);
    })
    .unwrap();
    assert_eq!(*seen.lock().unwrap(), (22, 22));
    // Tout sauf le MPD (déjà lu) et les fichiers complets.
    assert_eq!(e.gets().len() - first, 21 - kept.len());
    assert_eq!(out.missing.len(), 1);
    assert_eq!(out.missing[0].url, e.server.url("/seg-0-4.m4s"));
    assert!(table(&folder).head.done);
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
            .replace("<ProgramInformation>", "<ProgramInformation lang=\"é\">")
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
        let out = e.copy(&p);
        let text = std::fs::read_to_string(&out.manifest).expect("UTF-8");
        let head = text.lines().next().unwrap().to_ascii_lowercase();
        assert!(!head.contains("16") && !head.contains("8859"), "{head}");
        assert!(text.contains("lang=\"é\""), "{text}");
        let original = ma_dash::decode(&bytes).unwrap().into_owned();
        assert_eq!(text.lines().count(), original.lines().count());
        assert_eq!(
            std::fs::read(out.folder.join("origine/manifest.mpd")).unwrap(),
            bytes
        );
        let (m, _) = open(&out.manifest);
        assert_eq!(m.variants.len(), 2);
    }
}

/// Bornes du plan, et ressource qui n'est pas un MPD.
#[covers("NET.DL.03")]
#[test]
fn plan_is_bounded_and_typed() {
    let e = env("dash_template_number", vec![]);
    let plan = |limits: &PlanLimits| e.plan_with(&ALL, limits);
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
        e.plan_with(&only(Vec::new()), &limits)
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
                // Jusqu'aux premières ressources.
                return want + 8 * DISK_BLOCK;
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
        let new = fresh(&p.origin);
        let r = copy_with(
            &p,
            e.dest.path(),
            &new,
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
    let (new, no) = (fresh(&p.origin), AtomicBool::new(false));
    let out = copy_with(&p, e.dest.path(), &new, 1, &Unreadable, &no, &|_| {}).unwrap();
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
    let (new, no) = (fresh(&p.origin), AtomicBool::new(false));
    let out = copy_with(&p, e.dest.path(), &new, 1, &budget, &no, &|_| {}).unwrap();
    assert!(out.missing.is_empty());
    assert!(
        budget.whole.load(Ordering::SeqCst),
        "aucun partiel écrit vu"
    );
    assert!(!budget.free.load(Ordering::SeqCst), "partiel sans verrou");
}

/// Copie élargie à une Representation, un fichier étranger à la place d'un de ses segments : gardé, et
/// le bilan le nomme avec la vraie raison, à chaque reprise.
#[covers("NET.DL.03")]
#[test]
fn occupied_segment_is_told_and_kept() {
    let e = env("dash_template_number", vec![]);
    let folder = e.copy(&e.plan(&only(vec![rep(0, 0)]))).folder;
    let path = folder.join("v2/seg-00002.m4s");
    std::fs::create_dir(folder.join("v2")).unwrap();
    std::fs::write(&path, b"temoin").unwrap();
    let p = e.plan(&only(vec![rep(0, 0), rep(0, 1)]));
    for _ in 0..2 {
        let out = again(&p, &folder, NO_LIMIT).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"temoin");
        assert_eq!(out.missing.len(), 1, "{:?}", out.missing);
        assert_eq!(out.missing[0].url, e.server.url("/seg-1-2.m4s"));
        let occupied = MissingReason::Occupied { path: path.clone() };
        assert_eq!(out.missing[0].reason, occupied);
    }
}

/// Entrée de liste irrésoluble : la Representation entière n'est pas copiée. Le bilan le dit de
/// l'adresse, valide, qui la désigne, et la table de même, s'il y en a une : cette adresse n'est pas « refusée ».
#[covers("NET.DL.03", "COPY.TABLE.01")]
#[test]
fn a_representation_with_an_unresolvable_entry_is_uncopiable() {
    for (init, second) in [("i.mp4", "http://["), ("http://[", "b.m4s")] {
        let dir = tempfile::tempdir().unwrap();
        let mpd = format!(
            "<?xml version=\"1.0\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
             mediaPresentationDuration=\"PT4S\" minBufferTime=\"PT1S\" \
             profiles=\"urn:mpeg:dash:profile:full:2011\">\n<Period>\n\
             <AdaptationSet mimeType=\"video/mp4\">\n\
             <Representation id=\"a\" bandwidth=\"1000\" codecs=\"avc1.42c01e\">\
             <SegmentList duration=\"2\"><Initialization sourceURL=\"{init}\"/>\
             <SegmentURL media=\"a\"/><SegmentURL media=\"{second}\"/></SegmentList>\
             </Representation>\n</AdaptationSet>\n</Period>\n</MPD>\n"
        );
        std::fs::write(dir.path().join("m.mpd"), mpd).unwrap();
        let server = TestServer::start(dir.path().to_path_buf());
        let (url, no) = (server.url("/m.mpd"), AtomicBool::new(false));
        let p = plan_dash(&client(), &url, &ALL, Names::new(), &no).unwrap();
        // L'entrée elle-même, si elle est citée, est refusée ; la Representation, non.
        let cited = p.missing.iter();
        let found: Vec<_> = cited
            .filter(|m| m.reason != MissingReason::Refused)
            .collect();
        let [missing] = found[..] else {
            panic!("{:?}", p.missing);
        };
        assert_eq!(missing.reason, MissingReason::Uncopiable, "{init}");
        assert!(missing.url.scheme() == "http", "{missing:?}");
        // Init irrésoluble : aucune adresse ne se calcule, le MPD désigne la Representation.
        let first = server.url("/a");
        assert_eq!(missing.url == first, init == "i.mp4", "{missing:?}");
        assert_eq!(p.uncopiable.contains(&first), init == "i.mp4");
        assert!(p.items.is_empty(), "{:?}", p.items);
    }
}
