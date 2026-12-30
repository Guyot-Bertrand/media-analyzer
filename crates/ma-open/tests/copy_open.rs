//! Ouverture d'une copie locale par sa table (`ma_open::ott::copy::open`, M8g, `COPY.OPEN.01`,
//! `COPY.TABLE.01`) : les manifestes reçus sont analysés à leurs adresses, les fichiers viennent de
//! la table, et le serveur (de test, local) ne reçoit aucune requête. Copies écrites à la main dans
//! un dossier temporaire supprimé à la fin.

// `assert!(!x.is_empty())` : une valeur affichée serait un segment entier.
#![allow(clippy::assert_is_empty)]

#[path = "common/copies.rs"]
mod copies;
#[path = "common/copying.rs"]
mod copying;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use copies::Made;
use ma_core::{Param, Severity};
use ma_io::{IoError, NetErrorKind, NotCopied};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::copy::names::Names;
use ma_open::ott::copy::open::{CopyResolver, Found, LocalCopy, State, find};
use ma_open::ott::copy::table::{Entry, TableFault, Why};
use ma_open::ott::copy::{CopyChoice, CopyPlan, DashCopyChoice, plan_dash, plan_hls};
use ma_open::ott::{
    ControlEvent, ControlOptions, DashClock, DashControl, DashIndexes, Lacking, ManifestControl,
    MpdTime, NetResolver, OttFormat, OttManifest, RepRef, SegmentState, VariantRef, live_window,
    open_dash_manifest, open_manifest,
};
use ma_open::{
    FsResolver, Location, MediaFile, OpenError, RangeBody, Registry, Resolver, VariantInput,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, Workspace};
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::{Fault, TestServer};
use ma_trace::covers;
use url::Url;

fn net() -> NetResolver {
    NetResolver::remote(
        Arc::new(HttpClient::new(HttpConfig::default()).unwrap()),
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    )
}

fn found(path: &Path) -> Arc<LocalCopy> {
    match find(path).expect("table lue") {
        Found::Copy(c) => c,
        Found::Ordinary => panic!("copie attendue : {}", path.display()),
    }
}

fn resolver(copy: &Arc<LocalCopy>) -> Arc<dyn Resolver> {
    Arc::new(CopyResolver::new(Arc::clone(copy), net()))
}

fn read(loc: &Location, dash: bool, r: &Arc<dyn Resolver>) -> Result<Arc<OttManifest>, OpenError> {
    let no = AtomicBool::new(false);
    if dash {
        open_dash_manifest(loc, r, &no)
    } else {
        open_manifest(loc, r, &no)
    }
}

/// Copie ouverte par `path` : son manifeste et son résolveur.
fn opened(path: &Path) -> Result<(Arc<OttManifest>, Arc<dyn Resolver>), OpenError> {
    let copy = found(path);
    let dash = copy.head.format == ma_open::ott::copy::ManifestKind::Dash;
    let r = resolver(&copy);
    let m = read(&Location::File(path.to_owned()), dash, &r)?;
    Ok((m, r))
}

/// Message d'un manifeste, d'un contrôle ou de la base.
#[derive(Debug)]
struct Said {
    id: String,
    severity: Severity,
    params: Vec<(String, Param)>,
}

impl From<ma_core::Message> for Said {
    fn from(m: ma_core::Message) -> Said {
        Said {
            id: m.id.to_owned(),
            severity: m.severity,
            params: m
                .params
                .iter()
                .map(|(n, v)| ((*n).to_owned(), v.clone()))
                .collect(),
        }
    }
}

struct Never;

impl DashClock for Never {
    fn now(&self) -> MpdTime {
        MpdTime { unix_ns: 0 }
    }
}

/// Messages du manifeste et de son contrôle de fond, mené à sa fin.
fn control(m: &OttManifest, r: &Arc<dyn Resolver>) -> Vec<Said> {
    let mut events = Vec::new();
    let no = AtomicBool::new(false);
    // La reconstitution est demandée : une copie ne la fait pas.
    let opts = ControlOptions {
        reconstruct_live: true,
        ..ControlOptions::default()
    };
    match m.format {
        OttFormat::Dash => {
            let indexes = DashIndexes::default();
            DashControl::run_at(m, &opts, &indexes, r, &no, &Never, &mut |e| events.push(e));
        }
        _ => ManifestControl::run(m, &opts, r, &no, &mut |e| events.push(e)),
    }
    assert!(matches!(events.last(), Some(ControlEvent::Progress(p)) if *p >= 1.0));
    let mut out = findings(m);
    out.extend(events.into_iter().filter_map(|e| match e {
        ControlEvent::Message(m) => Some(m.into()),
        _ => None,
    }));
    out
}

fn findings(m: &OttManifest) -> Vec<Said> {
    m.finding_messages().into_iter().map(Said::from).collect()
}

/// `which` ouverte et indexée jusqu'au bout.
fn variant(
    m: &Arc<OttManifest>,
    which: VariantRef,
    r: &Arc<dyn Resolver>,
) -> Result<Box<dyn MediaFile>, OpenError> {
    let ws = Arc::new(Workspace::temporary().unwrap());
    let input = VariantInput {
        resolver: Arc::clone(r),
        cache: ws.create_seg_cache().unwrap(),
        cancel: Arc::new(AtomicBool::new(false)),
        workspace: Arc::clone(&ws),
        reconstructed: None,
        dash_indexes: None,
    };
    let store = ws.create_store(StoreOptions::default()).unwrap();
    let media = Registry::mvp().open_variant(m, which, input, store)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match media.index_end() {
            Some(end) => {
                end.expect("indexation menée au bout");
                return Ok(media);
            }
            None => assert!(Instant::now() < deadline, "indexation sans fin"),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Images d'un média : octets de chacune, dans l'ordre de décodage.
fn pictures(m: &dyn MediaFile) -> Vec<Vec<u8>> {
    let source = m.source(m.videos()[0].id).expect("vidéo");
    (0..source.len())
        .map(|i| {
            let mut out = Vec::new();
            source.read_au(i, &mut out).expect("image lue");
            out
        })
        .collect()
}

/// Messages de la base, sans leur rang.
fn stored(m: &dyn MediaFile) -> Vec<Said> {
    m.store().flush().unwrap();
    let all = m
        .store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000);
    let said = all.unwrap().into_iter().map(|m| Said {
        id: m.id,
        severity: m.severity,
        params: m.params,
    });
    said.collect()
}

/// Textes triés, sans les messages propres à la copie.
fn texts(msgs: &[Said]) -> Vec<String> {
    let mut out: Vec<String> = msgs
        .iter()
        .filter(|m| !m.id.starts_with("ott-local-copy"))
        .map(|m| format!("{m:?}"))
        .collect();
    out.sort();
    out
}

fn text<'a>(m: &'a Said, name: &str) -> &'a str {
    match m.params.iter().find(|p| p.0 == name) {
        Some((_, Param::Text(t))) => t,
        p => panic!("{name} : {p:?}"),
    }
}

fn of<'a>(msgs: &'a [Said], id: &str) -> Vec<&'a Said> {
    msgs.iter().filter(|m| m.id == id).collect()
}

fn no_error(msgs: &[Said]) {
    let worst = msgs.iter().find(|m| m.severity == Severity::Error);
    assert!(worst.is_none(), "{worst:?}");
}

fn kind<T>(r: Result<T, IoError>) -> NetErrorKind {
    match r {
        Err(IoError::Net { kind, .. }) => kind,
        Err(e) => panic!("{e:?}"),
        Ok(_) => panic!("lu"),
    }
}

/// Genre d'échec, le même par chaque lecture du résolveur.
fn refusal(r: &dyn Resolver, url: &Url) -> NetErrorKind {
    let loc = Location::Url(url.clone());
    let kinds = [
        kind(r.open(&loc)),
        kind(r.read_known(&loc, 0..1, false)),
        kind(r.read_known(&loc, 0..1, true)),
        kind(r.read_capped(&loc, 1 << 20)),
        kind(r.probe_size(&loc)),
        kind(r.read_head(&loc, 0..1)),
        kind(r.read_if(&loc, 1 << 20, |_| Some(true))),
        kind(r.read_range(&loc, 0..1)),
        kind(r.read_sized(&loc, 0..1)),
    ];
    assert!(kinds.iter().all(|k| *k == kinds[0]), "{kinds:?}");
    kinds[0].clone()
}

struct Hls {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    server: TestServer,
    fx: HlsFixture,
}

fn hls(spec: &HlsSpec) -> Hls {
    let fx = HlsFixture::build(spec);
    Hls {
        server: TestServer::start(fx.dir().to_path_buf()),
        fx,
    }
}

impl Hls {
    fn copy(&self, variants: &[usize]) -> Made {
        copies::hls(&self.fx, variants, |p| self.server.url(p))
    }

    fn untouched(&self) {
        assert_eq!(self.server.requests(), [], "requête au serveur");
    }
}

fn dash_server(edits: Vec<MpdEdit>) -> (TestServer, DashFixture) {
    let mut spec = DashSpec::new("dash_template_number");
    spec.edits = edits;
    let fx = DashFixture::build(&spec);
    (TestServer::start(fx.dir.path().to_path_buf()), fx)
}

/// La copie `root` donne, sans aucune requête, les messages et les images du manifeste `url`.
fn like_online(root: PathBuf, server: &TestServer, url: &Url) {
    let before = server.requests().len();
    let (m, r) = opened(&root).expect("copie ouverte");
    assert_eq!(m.location, Location::File(root), "emplacement montré");
    let msgs = control(&m, &r);
    let media: Vec<_> = (0..u32::try_from(m.variants.len()).unwrap())
        .map(|v| variant(&m, VariantRef::Variant(v), &r).expect("variante"))
        .collect();
    assert_eq!(server.requests().len(), before, "requête au serveur");

    let online: Arc<dyn Resolver> = Arc::new(net());
    let is_dash = m.format == OttFormat::Dash;
    let o = read(&Location::Url(url.clone()), is_dash, &online).expect("en ligne");
    assert_eq!(m.variants, o.variants);
    // La copie DASH n'a pas pris l'audio.
    let mut own = texts(&msgs);
    own.retain(|t| !t.contains("dash-rep-not-copied"));
    let mut there = texts(&control(&o, &online));
    there.retain(|t| !is_dash || !t.contains("rendition"));
    assert_eq!(own, there);
    for (v, media) in media.iter().enumerate() {
        let which = VariantRef::Variant(u32::try_from(v).unwrap());
        let other = variant(&o, which, &online).expect("en ligne");
        assert_eq!(pictures(media.as_ref()), pictures(other.as_ref()));
        assert_eq!(
            texts(&stored(media.as_ref())),
            texts(&stored(other.as_ref()))
        );
        let locality = |m: &dyn MediaFile| m.ott().unwrap().table.as_ref().unwrap().len();
        assert_eq!(locality(media.as_ref()), locality(other.as_ref()));
    }
}

/// Mêmes messages et mêmes images qu'en ligne, sans aucune requête ; les manifestes réécrits, qui
/// décrivent autre chose, ne sont pas ceux que l'analyse lit.
#[covers("COPY.OPEN.01")]
#[test]
fn copy_opens_without_any_request() {
    let dash = dash_server(Vec::new());
    let cases = [
        HlsSpec::new("ts_ref", 2, 3),
        HlsSpec::fmp4("hls_cmaf", 1, 3),
    ];
    let hls: Vec<Hls> = cases.iter().map(hls).collect();
    let mut made: Vec<(Made, &TestServer, Url)> = hls
        .iter()
        .map(|h| {
            let all = if h.fx.dir().join("v1").is_dir() { 2 } else { 1 };
            let all: Vec<usize> = (0..all).collect();
            (h.copy(&all), &h.server, h.server.url(h.fx.master()))
        })
        .collect();
    let (server, fx) = &dash;
    let copy = copies::dash(fx, &[0, 1], 1..=6, 0, |p| server.url(p));
    made.push((copy, server, server.url("manifest.mpd")));
    for (copy, server, url) in &made {
        like_online(copy.done(), server, url);
    }
}

/// Copies écrites par `run_copy` : ouvertes, elles donnent ce que donne le serveur. Une ressource
/// absente s'y dit, avec sa cause ; ce n'est jamais une copie sans erreur.
#[covers("COPY.OPEN.01", "NET.DL.02", "NET.DL.03")]
#[test]
fn a_run_copy_opens_like_online() {
    let hls: Vec<Hls> = [
        HlsSpec::new("ts_ref", 2, 3),
        HlsSpec::fmp4("hls_cmaf", 1, 3),
    ]
    .iter()
    .map(hls)
    .collect();
    let (server, _fx) = dash_server(Vec::new());
    let video = DashCopyChoice::default();
    let no = AtomicBool::new(false);
    let mut plans: Vec<(CopyPlan, &TestServer, String)> = Vec::new();
    for h in &hls {
        let url = h.server.url(h.fx.master());
        let all = CopyChoice::default();
        let p = plan_hls(&copying::client(), &url, &all, Names::new(), true, &no);
        plans.push((p.unwrap(), &h.server, h.fx.segment(0, 1)));
    }
    let url = server.url("manifest.mpd");
    let p = plan_dash(&copying::client(), &url, &video, Names::new(), &no);
    plans.push((p.unwrap(), &server, "seg-0-2.m4s".to_owned()));
    for (p, server, segment) in &plans {
        let dest = tempfile::tempdir().unwrap();
        let out = copying::copy(p, dest.path());
        assert_eq!(out.missing, []);
        like_online(out.manifest, server, &p.origin);

        server.fault(segment, Fault::NotFound);
        let out = copying::copy(p, dest.path());
        assert_eq!(out.missing.len(), 1, "{:?}", out.missing);
        let (m, r) = opened(&out.manifest).expect("copie ouverte");
        let before = server.requests().len();
        let msgs = control(&m, &r);
        let at = server.url(segment);
        let errors: Vec<_> = msgs
            .iter()
            .filter(|m| m.severity == Severity::Error)
            .collect();
        assert!(
            !errors.is_empty(),
            "copie incomplète sans erreur : {msgs:?}"
        );
        assert!(
            errors
                .iter()
                .any(|m| format!("{m:?}").contains(at.as_str())),
            "{errors:?}"
        );
        assert_eq!(server.requests().len(), before, "requête au serveur");
    }
}

/// Une adresse que la table ne cite pas : aucune lecture ne l'invente, aucune requête ne part. Une
/// variante non choisie est « non copiée ».
#[covers("COPY.OPEN.01")]
#[test]
fn unknown_address_is_not_copied_without_request() {
    let h = hls(&HlsSpec::new("ts_ref", 2, 2));
    let made = h.copy(&[0]);
    let (m, r) = opened(&made.done()).unwrap();
    for path in [h.fx.media(1), h.fx.segment(1, 0), "ailleurs.bin".into()] {
        assert_eq!(
            refusal(r.as_ref(), &h.server.url(&path)),
            NetErrorKind::NotCopied(NotCopied::Unlisted)
        );
        let loc = Location::Url(h.server.url(&path));
        assert_eq!(
            kind(r.exists(&loc)),
            NetErrorKind::NotCopied(NotCopied::Unlisted)
        );
    }
    // Même adresse, requête différente : une autre ressource ; un fragment n'y change rien.
    let known = h.server.url(&h.fx.segment(0, 0));
    let mut other = known.clone();
    other.set_query(Some("x=1"));
    assert_eq!(
        refusal(r.as_ref(), &other),
        NetErrorKind::NotCopied(NotCopied::Unlisted)
    );
    let mut same = known.clone();
    same.set_fragment(Some("t=1"));
    let same = r.open(&Location::Url(same));
    assert!(same.is_ok(), "{:?}", same.err());

    let msgs = control(&m, &r);
    no_error(&msgs);
    let said = of(&msgs, "hls-playlist-not-copied");
    assert_eq!(said.len(), 1);
    assert_eq!(text(said[0], "uri"), h.server.url(&h.fx.media(1)).as_str());
    let e = variant(&m, VariantRef::Variant(1), &r)
        .err()
        .expect("non choisie");
    assert!(matches!(e, OpenError::NotCopied), "{e:?}");
    h.untouched();
}

/// Seule une ligne `distant` se demande au serveur, par toutes les lectures.
#[covers("COPY.OPEN.01")]
#[test]
fn only_remote_entries_go_online() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 2));
    std::fs::write(h.fx.dir().join("cle.bin"), [7u8; 16]).unwrap();
    let mut made = h.copy(&[0]);
    let key = h.server.url("cle.bin");
    made.table.entries.push(Entry::Remote { url: key.clone() });
    let copy = found(&made.done());
    let r = resolver(&copy);
    assert_eq!(copy.state(&key), State::Remote);
    assert!(
        r.open(&Location::Url(h.server.url(&h.fx.segment(0, 0))))
            .is_ok()
    );
    h.untouched();
    let loc = Location::Url(key);
    assert_eq!(r.read_capped(&loc, 100).unwrap(), [7; 16]);
    let part = r.read_range(&loc, 0..4).unwrap();
    assert_eq!(part, RangeBody::Range(vec![7; 4]));
    assert_eq!(r.read_known(&loc, 0..16, true).unwrap(), [7; 16]);
    assert!(r.exists(&loc).unwrap());
    let asked = h.server.requests();
    assert!(
        asked.len() >= 4 && asked.iter().all(|q| q.1 == "/cle.bin"),
        "{asked:?}"
    );
}

/// Representation DASH non choisie : « non copiée », à l'ouverture comme au contrôle, sans requête.
#[covers("COPY.OPEN.01")]
#[test]
fn unchosen_representation_is_not_copied_without_request() {
    let (server, fx) = dash_server(Vec::new());
    let made = copies::dash(&fx, &[1], 1..=6, 0, |p| server.url(p));
    let (m, r) = opened(&made.done()).unwrap();
    let msgs = control(&m, &r);
    no_error(&msgs);
    let said = of(&msgs, "dash-rep-not-copied");
    // La vidéo non choisie, et l'audio.
    assert_eq!(said.len(), 2, "{msgs:?}");
    assert!(
        said.iter()
            .all(|m| m.severity == Severity::Info && text(m, "online") == "no")
    );
    let e = variant(&m, VariantRef::Variant(0), &r)
        .err()
        .expect("non choisie");
    assert!(matches!(e, OpenError::NotCopied), "{e:?}");
    assert!(!pictures(variant(&m, VariantRef::Variant(1), &r).unwrap().as_ref()).is_empty());
    assert_eq!(server.requests(), []);
}

/// Segment que le serveur refusait déjà (404) : mêmes messages qu'en ligne. Sans cause du réseau, il
/// n'est « pas dans la copie ».
#[covers("COPY.OPEN.01")]
#[test]
fn absent_keeps_its_cause() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 3));
    let mut made = h.copy(&[0]);
    made.absent("v1/seg-00002.ts", Why::Net(NetErrorKind::Status(404)));
    std::fs::remove_file(h.fx.dir().join(h.fx.segment(0, 1))).unwrap();
    let (m, r) = opened(&made.done()).unwrap();
    let url = h.server.url(&h.fx.segment(0, 1));
    assert_eq!(refusal(r.as_ref(), &url), NetErrorKind::Status(404));
    assert!(!r.exists(&Location::Url(url)).unwrap());
    let msgs = control(&m, &r);
    let media = variant(&m, VariantRef::Variant(0), &r).unwrap();
    h.untouched();
    let lost = stored(media.as_ref());
    let lost = of(&lost, "ott-segment-lost");
    assert_eq!((lost.len(), lost[0].severity), (1, Severity::Error));
    let online: Arc<dyn Resolver> = Arc::new(net());
    let o = read(&Location::Url(h.server.url(h.fx.master())), false, &online).unwrap();
    assert_eq!(texts(&msgs), texts(&control(&o, &online)));
    let other = variant(&o, VariantRef::Variant(0), &online).unwrap();
    assert_eq!(
        texts(&stored(media.as_ref())),
        texts(&stored(other.as_ref()))
    );

    for (why, cause) in [
        (Why::NotMedia, NotCopied::NotMedia),
        (Why::Unreadable, NotCopied::Unreadable),
        (Why::Place, NotCopied::Place),
        (Why::Gap, NotCopied::Unlisted),
    ] {
        let mut made = h.copy_present(why);
        made.table.head.live = false;
        let (_, r) = opened(&made.done()).unwrap();
        let url = h.server.url(&h.fx.segment(0, 0));
        assert_eq!(refusal(r.as_ref(), &url), NetErrorKind::NotCopied(cause));
    }

    // DASH : demandée, et refusée en entier, ce n'est pas une Representation non choisie.
    let (server, fx) = dash_server(Vec::new());
    let mut made = copies::dash(&fx, &[0], 1..=6, 0, |p| server.url(p));
    for n in 1..=6 {
        let gone = Why::Net(NetErrorKind::Status(404));
        made.absent(&format!("v1/seg-{n:05}.m4s"), gone);
    }
    let (m, r) = opened(&made.done()).unwrap();
    let msgs = control(&m, &r);
    let lost = of(&msgs, "dash-segment-unreachable");
    assert_eq!(lost.len(), 6, "{msgs:?}");
    assert!(
        lost.iter()
            .all(|m| m.severity == Severity::Error && text(m, "error") == "status")
    );
    assert_eq!(server.requests(), []);
}

impl Hls {
    /// Copie dont le 1er segment est absent pour `why`.
    fn copy_present(&self, why: Why) -> Made {
        let fx = &self.fx;
        let mut made = copies::hls(fx, &[], |p| self.server.url(p));
        let url = self.server.url(&fx.segment(0, 0));
        made.table.entries.push(Entry::Absent {
            local: copies::name("v1/seg-00001.ts"),
            why,
            last: url.clone(),
            url,
        });
        made
    }
}

type Alter = fn(&Path);

/// Fichier d'une copie effacé, tronqué, allongé ou remplacé par un lien : une erreur, qui accuse la
/// copie, et le reste s'analyse.
#[covers("COPY.OPEN.01", "COPY.TABLE.01")]
#[test]
fn altered_file_blames_the_copy() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 3));
    let alter: [(&str, Alter); 5] = [
        ("effacé", |p| std::fs::remove_file(p).unwrap()),
        ("tronqué", |p| {
            let f = std::fs::File::options().write(true).open(p).unwrap();
            f.set_len(188).unwrap();
        }),
        ("allongé", |p| {
            let mut bytes = std::fs::read(p).unwrap();
            bytes.extend([0; 188]);
            std::fs::write(p, bytes).unwrap();
        }),
        ("lien", |p| {
            let there = p.with_file_name("ailleurs.ts");
            std::fs::rename(p, &there).unwrap();
            std::os::unix::fs::symlink(there, p).unwrap();
        }),
        ("dossier", |p| {
            std::fs::remove_file(p).unwrap();
            std::fs::create_dir(p).unwrap();
        }),
    ];
    for (what, alter) in alter {
        let made = h.copy(&[0]);
        let root = made.done();
        alter(&made.root.join("v1/seg-00002.ts"));
        let (m, r) = opened(&root).unwrap();
        let url = h.server.url(&h.fx.segment(0, 1));
        assert_eq!(
            refusal(r.as_ref(), &url),
            NetErrorKind::CopyAltered,
            "{what}"
        );
        let msgs = control(&m, &r);
        let media = variant(&m, VariantRef::Variant(0), &r).unwrap();
        let base = stored(media.as_ref());
        for (msgs, id) in [
            (&msgs, "hls-segment-unreachable"),
            (&base, "ott-segment-lost"),
        ] {
            let said = of(msgs, id);
            assert_eq!(said.len(), 1, "{what}, {id}");
            assert_eq!(said[0].severity, Severity::Error, "{what}, {id}");
            assert_eq!(text(said[0], "error"), "copy-altered", "{what}, {id}");
        }
        assert!(!pictures(media.as_ref()).is_empty(), "{what}");
    }
    h.untouched();
}

/// Débit moyen : sur la partie reçue seule, il n'est pas jugé, et c'est dit. Toute reçue, il l'est.
#[covers("COPY.OPEN.01")]
#[test]
fn average_bandwidth_needs_every_segment() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 3));
    copies::uneven(&h.fx, 1);
    let (whole, mut part) = (h.copy(&[0]), h.copy(&[0]));
    part.expected("v1/seg-00002.ts");
    let (m, r) = opened(&whole.done()).unwrap();
    let msgs = control(&m, &r);
    assert!(
        !msgs.iter().any(|m| m.id.contains("average-bandwidth")),
        "{msgs:?}"
    );

    let (m, r) = opened(&part.done()).unwrap();
    let msgs = control(&m, &r);
    assert!(
        of(&msgs, "hls-average-bandwidth-off").is_empty(),
        "{msgs:?}"
    );
    let said = of(&msgs, "hls-average-bandwidth-partial");
    assert_eq!(said.len(), 1, "{msgs:?}");
    assert_eq!(said[0].severity, Severity::Info);
    assert!(said[0].params.contains(&("count".into(), Param::UInt(1))));
    h.untouched();
}

/// Ce qui n'est pas entier : un segment, l'init seule ou la playlist manque, quelle qu'en soit la cause. Un
/// segment que la playlist déclare absent n'en est pas ; un manifeste lu au serveur n'a rien d'incomplet.
#[covers("COPY.OPEN.01")]
#[test]
fn lacking_lists_what_is_not_whole() {
    let h = hls(&HlsSpec::fmp4("hls_cmaf", 2, 2));
    let lacking = |made: &Made| opened(&made.done()).unwrap().0.lacking();
    let of = |variants: &[u32]| Lacking {
        variants: variants.iter().copied().collect(),
        ..Lacking::default()
    };
    assert_eq!(lacking(&h.copy(&[0, 1])), of(&[]));
    assert_eq!(lacking(&h.copy(&[1])), of(&[0]));
    for local in ["v1/init.mp4", "v1/seg-00002.m4s"] {
        for why in [Why::Place, Why::Net(NetErrorKind::Status(404))] {
            let mut made = h.copy(&[0, 1]);
            made.absent(local, why);
            assert_eq!(lacking(&made), of(&[0]), "{local}");
        }
    }
    let online: Arc<dyn Resolver> = Arc::new(net());
    let o = read(&Location::Url(h.server.url(h.fx.master())), false, &online).unwrap();
    assert_eq!(o.lacking(), of(&[]));

    let h = hls(&HlsSpec::new("ts_ref", 1, 2));
    let media = h.fx.dir().join(h.fx.media(0));
    let text = std::fs::read_to_string(&media).unwrap();
    let at = text.rfind("#EXTINF").unwrap();
    let text = format!("{}#EXT-X-GAP\n{}", &text[..at], &text[at..]);
    std::fs::write(&media, text).unwrap();
    let mut made = h.copy(&[0]);
    made.absent("v1/seg-00002.ts", Why::Gap);
    assert_eq!(lacking(&made), of(&[]));

    let (server, fx) = dash_server(Vec::new());
    let one = HashSet::from([RepRef {
        period: 0,
        set: 0,
        rep: 0,
    }]);
    for local in [None, Some("v1/init.mp4"), Some("v1/seg-00004.m4s")] {
        let mut made = copies::dash(&fx, &[0], 1..=6, 0, |p| server.url(p));
        if let Some(local) = local {
            made.absent(local, Why::Place);
        }
        let got = lacking(&made).reps;
        assert_eq!(
            got.is_superset(&one),
            local.is_some(),
            "{local:?} : {got:?}"
        );
        assert!(!got.is_empty(), "les autres ne sont pas choisies");
    }
}

/// Le message dit la cause que la table garde.
#[covers("COPY.OPEN.01")]
#[test]
fn not_copied_says_the_recorded_cause() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 4));
    for (why, code) in [
        (Why::NotMedia, "not-copied-not-media"),
        (Why::Unreadable, "not-copied-unreadable"),
        (Why::Place, "not-copied-place"),
        (Why::Net(NetErrorKind::Status(404)), "status"),
    ] {
        let mut made = h.copy(&[0]);
        made.absent("v1/seg-00002.ts", why);
        let (m, r) = opened(&made.done()).unwrap();
        let msgs = control(&m, &r);
        let base = stored(variant(&m, VariantRef::Variant(0), &r).unwrap().as_ref());
        for (msgs, id) in [
            (&msgs, "hls-segment-unreachable"),
            (&base, "ott-segment-lost"),
        ] {
            let said = of(msgs, id);
            assert_eq!((said.len(), text(said[0], "error")), (1, code), "{id}");
        }
    }
    // Playlist fille : même règle.
    let h = hls(&HlsSpec::new("ts_ref", 2, 2));
    let mut made = h.copy(&[0]);
    let url = h.server.url(&h.fx.media(1));
    made.table.entries.push(Entry::Absent {
        local: copies::name("v2/index.m3u8"),
        why: Why::Unreadable,
        last: url.clone(),
        url,
    });
    let (m, _) = opened(&made.done()).unwrap();
    let msgs = findings(&m);
    let said = of(&msgs, "hls-playlist-not-copied");
    assert_eq!(text(said[0], "reason"), "not-copied-unreadable");
}

/// Fichier tronqué alors qu'il est ouvert : la copie est en cause, pas un serveur.
#[covers("COPY.OPEN.01")]
#[test]
fn file_cut_while_open_blames_the_copy() {
    use ma_io::ReadAt as _;
    let h = hls(&HlsSpec::new("ts_ref", 1, 2));
    let made = h.copy(&[0]);
    let (_, r) = opened(&made.done()).unwrap();
    let loc = Location::Url(h.server.url(&h.fx.segment(0, 1)));
    let source = r.open(&loc).unwrap();
    let path = made.root.join("v1/seg-00002.ts");
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_len(100).unwrap();
    let mut buf = [0; 188];
    assert_eq!(
        kind(source.read_at(188, &mut buf)),
        NetErrorKind::CopyAltered
    );
    assert_eq!(kind(source.check_unchanged()), NetErrorKind::CopyAltered);
}

/// Fichier qui disparaît après l'ouverture : la lecture suivante le dit, sans requête.
#[covers("COPY.OPEN.01")]
#[test]
fn file_lost_while_open_blames_the_copy() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 2));
    let made = h.copy(&[0]);
    let (_, r) = opened(&made.done()).unwrap();
    let loc = Location::Url(h.server.url(&h.fx.segment(0, 1)));
    assert!(r.read_known(&loc, 0..188, false).is_ok());
    std::fs::remove_file(made.root.join("v1/seg-00002.ts")).unwrap();
    let e = kind(r.read_known(&loc, 0..188, false));
    assert_eq!(e, NetErrorKind::CopyAltered);
    h.untouched();
}

/// La copie déplacée, ou atteinte par un lien vers son dossier, s'ouvre encore.
#[covers("COPY.OPEN.01")]
#[test]
fn moved_copy_still_opens() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 2));
    let made = h.copy(&[0]);
    made.done();
    let moved = made.dir.path().join("Autre Dossier (é)");
    std::fs::rename(&made.root, &moved).unwrap();
    let link = made.dir.path().join("lien");
    std::os::unix::fs::symlink(&moved, &link).unwrap();
    for dir in [moved, link] {
        let (m, r) = opened(&dir.join("index.m3u8")).unwrap();
        let msgs = control(&m, &r);
        no_error(&msgs);
        assert!(!of(&msgs, "ott-local-copy").is_empty());
        assert!(variant(&m, VariantRef::Variant(0), &r).is_ok());
    }
    h.untouched();
}

/// Playlist fille réécrite, et originaux sous `origine/` : la table les trouve, un étage plus haut.
#[covers("COPY.OPEN.01")]
#[test]
fn child_playlist_and_original_open_through_the_table() {
    let h = hls(&HlsSpec::new("ts_ref", 2, 2));
    let made = h.copy(&[0, 1]);
    made.done();
    for (path, media, variants) in [
        ("index.m3u8", false, 2),
        ("origine/index.m3u8", false, 2),
        ("v2/index.m3u8", true, 1),
        ("origine/v2-index.m3u8", true, 1),
    ] {
        let (m, r) = opened(&made.root.join(path)).unwrap();
        assert_eq!(m.is_media_playlist(), media, "{path}");
        assert_eq!(m.variants.len(), variants, "{path}");
        let last = m.variants.last().unwrap();
        assert_eq!(last.uri, h.server.url(&h.fx.media(1)).as_str(), "{path}");
        let which = VariantRef::Variant(last.id);
        let media = variant(&m, which, &r).expect(path);
        assert!(!pictures(media.as_ref()).is_empty(), "{path}");
    }
    h.untouched();
}

fn ordinary(path: &Path) {
    let r = find(path).expect("pas de table");
    assert!(matches!(r, Found::Ordinary), "{}", path.display());
}

#[covers("COPY.OPEN.01")]
#[test]
fn no_table_is_an_ordinary_manifest() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 2));
    ordinary(&h.fx.dir().join(h.fx.master()));
    ordinary(&h.fx.dir().join(h.fx.media(0)));
    // Présente, elle ne cite pas ce manifeste.
    let made = h.copy(&[0]);
    made.done();
    for other in ["autre.m3u8", "Autre.m3u8", "v1/autre.m3u8", "a/b/c.m3u8"] {
        made.put(other, copies::WRONG_MEDIA.as_bytes());
        ordinary(&made.root.join(other));
    }
}

#[covers("COPY.TABLE.01")]
#[test]
fn unrelated_text_file_is_not_a_table() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("v1")).unwrap();
    let paths = ["index.m3u8", "v1/index.m3u8"].map(|p| dir.path().join(p));
    for p in &paths {
        std::fs::write(p, copies::WRONG_MEDIA).unwrap();
    }
    let table = dir.path().join("correspondance.txt");
    for text in [
        "",
        "notes de réunion\n",
        "media-analyzer correspondance\n",
        "\u{0}\u{1}",
    ] {
        std::fs::write(&table, text).unwrap();
        for p in &paths {
            ordinary(p);
        }
    }
    std::fs::remove_file(&table).unwrap();
    std::fs::create_dir(&table).unwrap();
    for p in &paths {
        ordinary(p);
    }
}

/// Table illisible (droits) : dite comme telle, jamais « pas une table ».
#[covers("COPY.TABLE.01")]
#[test]
fn unreadable_table_is_said() {
    use std::os::unix::fs::PermissionsExt;
    let h = hls(&HlsSpec::new("ts_ref", 1, 2));
    let made = h.copy(&[0]);
    made.done();
    let table = made.root.join("correspondance.txt");
    std::fs::set_permissions(&table, PermissionsExt::from_mode(0o000)).unwrap();
    if std::fs::File::open(&table).is_ok() {
        return; // Compte administrateur : les droits ne l'arrêtent pas.
    }
    // Et c'est elle que le message nomme, pas le manifeste.
    for path in ["index.m3u8", "v1/index.m3u8"] {
        let e = find(&made.root.join(path)).expect_err("illisible");
        assert_eq!(e.message_id(), "open-copy-table", "{e:?}");
    }
}

fn fault(path: &Path) -> TableFault {
    let e = match find(path) {
        Err(e) => e,
        Ok(Found::Copy(_)) => opened(path).err().expect("copie refusée"),
        Ok(Found::Ordinary) => panic!("ordinaire : {}", path.display()),
    };
    assert_eq!(e.message_id(), "open-copy-table");
    match e {
        OpenError::CopyTable(f) => f,
        e => panic!("{e:?}"),
    }
}

/// Table ou dossier trafiqués : la copie est refusée, ou le fichier accusé ; le témoin, hors de la
/// copie et valide, n'est jamais lu.
#[covers("COPY.TABLE.01")]
#[test]
#[allow(clippy::too_many_lines)] // une ligne par altération
fn tampered_table_reads_nothing_outside() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 3));
    let made = h.copy(&[0]);
    let root = made.done();
    let good = made.text();
    let table = made.root.join("correspondance.txt");
    // Témoin : les mêmes fichiers, donc lisibles et de la bonne taille s'ils étaient suivis.
    let outside = made.dir.path().join("dehors");
    let twin = |to: &str| -> PathBuf {
        std::fs::create_dir_all(&outside).unwrap();
        let p = outside.join(to);
        std::fs::copy(made.root.join("v1/seg-00001.ts"), &p).unwrap();
        p
    };
    let witness = twin("seg-00001.ts");
    twin("seg-00002.ts");

    let seg = "v1/seg-00001.ts";
    let abs = witness.display().to_string();
    let len = std::fs::metadata(&witness).unwrap().len().to_string();
    let first = h.server.url(&h.fx.segment(0, 0)).to_string();
    let sha = good.split('\t').find(|f| f.len() == 64).unwrap().to_owned();
    for (from, to, expected) in [
        (seg, "../dehors/seg-00001.ts", "Name"),
        (seg, abs.as_str(), "Name"),
        (seg, "v1/Seg-00001.ts", "Name"),
        (seg, "correspondance.txt", "Name"),
        (seg, ".verrou", "Name"),
        (seg, "origine", "Name"),
        (seg, "correspondance.txt/seg-00001.ts", "Name"),
        (seg, "origine/seg-00001.ts", "Name"),
        (seg, "v1/seg-00002.ts", "Duplicate"),
        (seg, "index.m3u8", "Duplicate"),
        ("\tindex.m3u8", "\tcorrespondance.txt/a.m3u8", "Name"),
        ("origine/index.m3u8", "index.m3u8", "Name"),
        ("origine/index.m3u8", "../dehors/index.m3u8", "Name"),
        ("\tindex.m3u8", "\tindex.txt", "Name"),
        ("\tindex.m3u8", "\torigine/x.m3u8", "Name"),
        ("correspondance 1", "correspondance 2", "Version"),
        (len.as_str(), "-1", "Line"),
        ("finie", "presque", "Line"),
        ("format\thls", "format\tdash", "Line"),
        ("\nadresse\thttp:", "\nadresse\tfile:", "Line"),
        ("direct\tnon", "direct\tpeut-etre", "Line"),
        ("audio=", "audio=2", "Line"),
        (sha.as_str(), &sha[2..], "Line"),
        ("--\n", "", "Line"),
        (first.as_str(), &format!("file://{abs}"), "Line"),
        (first.as_str(), "seg-00001.ts", "Line"),
        ("copie\tv1/seg-00001.ts", "attendu\tv1/seg-00001.ts", "Line"),
        ("copie\tv1/seg-00001.ts", "absent\tv1/seg-00001.ts", "Line"),
    ] {
        assert!(good.contains(from), "{from}");
        std::fs::write(&table, good.replacen(from, to, 1)).unwrap();
        let f = format!("{:?}", fault(&root));
        assert!(f.starts_with(expected), "{from} → {to} : {f}");
    }
    // Empreinte bien formée, mais d'autres octets ; manifeste reçu échangé, effacé, ou lien.
    let other = format!("{}{}", &sha[2..], &sha[..2]);
    std::fs::write(&table, good.replacen(&sha, &other, 1)).unwrap();
    assert_eq!(fault(&root), TableFault::Fingerprint);
    std::fs::write(&table, &good).unwrap();
    for original in ["origine/index.m3u8", "origine/v1-index.m3u8"] {
        let path = made.root.join(original);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, copies::WRONG_MEDIA).unwrap();
        assert_eq!(fault(&root), TableFault::Fingerprint, "{original} échangé");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(fault(&root), TableFault::Fingerprint, "{original} effacé");
        let same = outside.join("index.m3u8");
        std::fs::write(&same, &bytes).unwrap();
        std::os::unix::fs::symlink(&same, &path).unwrap();
        assert_eq!(fault(&root), TableFault::Fingerprint, "{original} lien");
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, &bytes).unwrap();
    }
    // La table elle-même est un lien, vers une table pourtant bonne.
    let real = outside.join("table.txt");
    std::fs::rename(&table, &real).unwrap();
    std::os::unix::fs::symlink(&real, &table).unwrap();
    assert_eq!(fault(&root), TableFault::Link);
    // Un étage plus haut, le lien d'un autre ne rend pas un manifeste suspect.
    ordinary(&made.root.join("v1/index.m3u8"));
    std::fs::remove_file(&table).unwrap();

    // « distant » d'un schéma local : rien n'est lu, rien n'est demandé.
    let local = Url::from_file_path(&witness).unwrap();
    let odd = [
        local.clone(),
        Url::parse(&format!("ftp://exemple.invalid{abs}")).unwrap(),
        Url::parse(&format!("x-ma-refused:file://{abs}")).unwrap(),
    ];
    let mut remote = h.copy(&[0]);
    let lines = odd.iter().map(|u| Entry::Remote { url: u.clone() });
    remote.table.entries.extend(lines);
    let (_, r) = opened(&remote.done()).unwrap();
    for u in &odd {
        assert_eq!(r.local_copy().unwrap().state(u), State::Remote);
        assert_eq!(refusal(r.as_ref(), u), NetErrorKind::Refused, "{u}");
    }
    // Même par un résolveur qui lit les fichiers.
    let files = NetResolver::local(
        Arc::new(HttpClient::new(HttpConfig::default()).unwrap()),
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    );
    let r = CopyResolver::new(Arc::clone(r.local_copy().unwrap()), files);
    assert_eq!(refusal(&r, &local), NetErrorKind::Refused);
    // Un chemin, ou un `file:` que la table ne cite pas, non plus.
    let file = Location::File(witness.clone());
    assert_eq!(kind(r.open(&file)), NetErrorKind::Refused);
    std::fs::write(&table, &good).unwrap();
    let (_, r) = opened(&root).unwrap();
    assert_eq!(
        refusal(r.as_ref(), &local),
        NetErrorKind::NotCopied(NotCopied::Unlisted)
    );

    // Segment, puis dossier, remplacés par un lien vers le témoin.
    let accused = |n: usize| {
        let (m, r) = opened(&root).unwrap();
        let media = variant(&m, VariantRef::Variant(0), &r);
        for k in 0..n {
            let url = h.server.url(&h.fx.segment(0, k));
            assert_eq!(refusal(r.as_ref(), &url), NetErrorKind::CopyAltered);
        }
        // Plus aucun segment : rien à ouvrir, et la copie est dite en cause.
        if n == 3 {
            let e = match media {
                Err(OpenError::Io(e)) => e,
                other => panic!("{:?}", other.err()),
            };
            assert_eq!(kind::<()>(Err(e)), NetErrorKind::CopyAltered);
            return;
        }
        let media = media.expect("les autres segments se lisent");
        let ott = media.ott().unwrap();
        let table = ott.table.as_ref().unwrap();
        for row in table.rows(0, u32::try_from(n).unwrap()) {
            let kind = NetErrorKind::CopyAltered;
            assert_eq!(row.state, SegmentState::Missing { kind });
        }
    };
    let inside = made.root.join(seg);
    let kept = made.root.join("garde");
    std::fs::rename(&inside, &kept).unwrap();
    std::os::unix::fs::symlink(&witness, &inside).unwrap();
    accused(1);
    std::fs::remove_file(&inside).unwrap();
    std::fs::rename(&kept, &inside).unwrap();
    accused(0);
    std::fs::copy(made.root.join("v1/index.m3u8"), outside.join("index.m3u8")).unwrap();
    std::fs::rename(made.root.join("v1"), made.root.join("garde")).unwrap();
    std::os::unix::fs::symlink(&outside, made.root.join("v1")).unwrap();
    accused(3);
    // La playlist fille, ouverte à travers ce lien, reste celle de la copie.
    let (m, _) = opened(&made.root.join("v1/index.m3u8")).unwrap();
    assert_eq!(m.variants[0].segments, 3);
    h.untouched();
}

/// La vue Manifeste montre les textes reçus, à leurs adresses ; il n'y a pas d'« original » à part.
#[covers("COPY.OPEN.01")]
#[test]
fn manifest_view_shows_the_original() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 2));
    let (m, _) = opened(&h.copy(&[0]).done()).unwrap();
    for (key, path) in [
        ("master", h.fx.master().to_owned()),
        ("variant:0", h.fx.media(0)),
    ] {
        let received = std::fs::read_to_string(h.fx.dir().join(&path)).unwrap();
        assert_eq!(m.text(key).unwrap().as_ref(), received, "{key}");
    }
    assert_eq!(m.variants[0].uri, h.server.url(&h.fx.media(0)).as_str());
    let msgs = findings(&m);
    let said = of(&msgs, "ott-local-copy");
    assert_eq!(text(said[0], "url"), h.server.url(h.fx.master()).as_str());
    assert!(of(&msgs, "ott-local-copy-partial").is_empty());

    let (server, fx) = dash_server(Vec::new());
    let made = copies::dash(&fx, &[0], 1..=6, 0, |p| server.url(p));
    let (m, _) = opened(&made.done()).unwrap();
    let received = std::fs::read_to_string(&fx.mpd).unwrap();
    assert_eq!(m.text("master").unwrap().as_ref(), received);
    assert_eq!(server.requests(), []);
}

/// Manifeste reçu après une redirection : ses URI se résolvent contre l'adresse finale.
#[covers("COPY.OPEN.01")]
#[test]
fn relative_uris_follow_the_final_address() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 2));
    let mut made = h.copy(&[0]);
    let asked =
        |p: &str| Url::parse(&format!("http://demo:motdepasse@exemple.invalid/{p}")).unwrap();
    made.table.head.manifests[0].url = asked("entree");
    made.table.head.url = asked("entree");
    let (m, r) = opened(&made.done()).unwrap();
    assert_eq!(m.variants[0].uri, h.server.url(&h.fx.media(0)).as_str());
    let msgs = findings(&m);
    let said = of(&msgs, "ott-local-copy");
    assert_eq!(text(said[0], "url"), asked("entree").as_str());
    assert!(variant(&m, VariantRef::Variant(0), &r).is_ok());
    let shown = format!("{:?}", r.local_copy().unwrap());
    assert!(
        shown.contains("exemple.invalid") && !shown.contains("motdepasse"),
        "{shown}"
    );
}

/// Copie d'un direct : sa fenêtre est celle de l'heure de la copie, quelle que soit l'horloge ; rien
/// n'y est reconstitué.
#[covers("COPY.OPEN.01")]
#[test]
fn live_window_is_the_copy_time() {
    let live = MpdEdit::Replace {
        from: "type=\"static\"\n\tmediaPresentationDuration=\"PT12.0S\"".into(),
        to: "type=\"dynamic\"\n\tavailabilityStartTime=\"2026-12-30T00:00:00Z\" timeShiftBufferDepth=\"PT4S\"".into(),
    };
    let (server, fx) = dash_server(vec![live]);
    // 9 s après le début : les segments 3 et 4 (de 2 s) au moins sont dans la fenêtre.
    let at = ma_dash::parse_datetime("2026-12-30T00:00:09Z").unwrap();
    let all = copies::dash(&fx, &[0], 1..=6, at.unix_ns, |p| server.url(p));
    let (m, _) = opened(&all.done()).unwrap();
    let rep = m.dash().unwrap().variant_reps[0];
    let window = live_window(m.dash().unwrap(), rep, at).unwrap();
    let first = u32::try_from(window.start).unwrap();
    let last = u32::try_from(window.end).unwrap() - 1;
    assert!(first > 1 && last > first && last < 6, "{window:?}");

    let mut made = copies::dash(&fx, &[0], first..=last, at.unix_ns, |p| server.url(p));
    made.table.head.live = true;
    let (m, r) = opened(&made.done()).unwrap();
    let msgs = control(&m, &r);
    no_error(&msgs);
    assert_eq!(of(&msgs, "ott-local-copy-live").len(), 1);
    assert!(
        !msgs.iter().any(|m| m.id.contains("reconstruct")),
        "{msgs:?}"
    );
    assert!(of(&msgs, "dash-live-edge-missing").is_empty(), "{msgs:?}");
    let media = variant(&m, VariantRef::Variant(0), &r).unwrap();
    let table = media.ott().unwrap().table.clone().unwrap();
    assert_eq!(table.len(), last - first + 1);

    // Le contrôle porte sur la même fenêtre : le segment absent en est le bord.
    let gone = Why::Net(NetErrorKind::Status(404));
    made.absent(&format!("v1/seg-{first:05}.m4s"), gone);
    let (m, r) = opened(&made.done()).unwrap();
    let msgs = control(&m, &r);
    let windows = of(&msgs, "dash-live-window");
    assert!(!windows.is_empty());
    assert!(
        windows
            .iter()
            .all(|w| text(w, "now") == "2026-12-30T00:00:09Z")
    );
    assert_eq!(of(&msgs, "dash-live-edge-missing").len(), 1, "{msgs:?}");
    assert_eq!(server.requests(), []);
}

/// Direct HLS copié : aucun segment n'est cherché hors de la playlist.
#[covers("COPY.OPEN.01")]
#[test]
fn live_playlist_is_not_reconstructed() {
    let mut spec = HlsSpec::new("ts_ref", 1, 4);
    spec.live = true;
    spec.window = Some((1, 2));
    let h = hls(&spec);
    let mut made = h.copy(&[0]);
    made.table.head.live = true;
    let (m, r) = opened(&made.done()).unwrap();
    let no = AtomicBool::new(false);
    let msgs = control(&m, &r);
    assert!(
        !msgs.iter().any(|m| m.id.contains("reconstruct")),
        "{msgs:?}"
    );
    let which = VariantRef::Variant(0);
    let asked = ma_open::ott::reconstruct_variant(&m, which, &r, &no, 0).unwrap();
    assert!(asked.0.is_none() && asked.1.is_empty());
    h.untouched();
}

/// Copie interrompue : ce qui n'est pas reçu est une information, jamais une erreur du flux ; un
/// contrôle qui en dépend n'est pas dit fait ; l'analyse va au bout du reste. Un fichier arrivé
/// depuis l'écriture de la table se lit.
#[covers("COPY.OPEN.01", "COPY.TABLE.01")]
#[test]
fn interrupted_copy_is_never_green() {
    let h = hls(&HlsSpec::new("ts_ref", 1, 4));
    let mut made = h.copy(&[0]);
    let (third, late) = ("v1/seg-00003.ts", "v1/seg-00004.ts");
    let bytes = std::fs::read(made.root.join(late)).unwrap();
    made.expected("v1/seg-00002.ts");
    made.expected(third);
    made.expected(late);
    made.put(late, &bytes);
    let root = made.done();
    // La taille d'un fichier « copie » fait foi, même dans une table en cours : autre, il est abîmé.
    let copy = found(&root);
    let (seg, address) = (
        copies::name("v1/seg-00001.ts"),
        h.server.url(&h.fx.segment(0, 0)),
    );
    let len = std::fs::metadata(root.parent().unwrap().join("v1/seg-00001.ts"));
    let len = len.unwrap().len();
    assert_eq!(copy.state(&address), State::Local(&seg, Some(len)));

    let (m, r) = opened(&root).unwrap();
    let msgs = control(&m, &r);
    let media = variant(&m, VariantRef::Variant(0), &r).unwrap();
    let base = stored(media.as_ref());
    let partial = of(&msgs, "ott-local-copy-partial");
    assert_eq!((partial.len(), partial[0].severity), (1, Severity::Info));
    for (msgs, id) in [
        (&msgs, "hls-segment-unreachable"),
        (&base, "ott-segment-lost"),
    ] {
        no_error(msgs);
        let said = of(msgs, id);
        assert_eq!(said.len(), 2, "{id}");
        assert!(
            said.iter()
                .all(|m| text(m, "error") == "not-copied-pending"),
            "{id}"
        );
    }
    assert!(!pictures(media.as_ref()).is_empty());
    h.untouched();

    let (server, fx) = dash_server(Vec::new());
    let mut made = copies::dash(&fx, &[0], 1..=6, 0, |p| server.url(p));
    made.expected("v1/seg-00004.m4s");
    let (m, r) = opened(&made.done()).unwrap();
    let msgs = control(&m, &r);
    no_error(&msgs);
    let said = of(&msgs, "dash-segment-unreachable");
    assert_eq!(
        (said.len(), text(said[0], "error")),
        (1, "not-copied-pending")
    );
    assert_eq!(
        of(&msgs, "dash-bandwidth-unchecked").len(),
        1,
        "débit non vérifié"
    );
    assert!(variant(&m, VariantRef::Variant(0), &r).is_ok());
    assert_eq!(server.requests(), []);
}
