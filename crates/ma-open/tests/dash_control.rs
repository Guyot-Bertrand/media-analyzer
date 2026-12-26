//! Contrôle de fond d'un MPD (`ma_open::ott::DashControl`, spec M8 §3.3) contre le serveur de test
//! local (`ma_testkit::http`) : index `sidx`, segments injoignables, durées mesurées, débit,
//! bornes, annulation. Aucune requête ne sort de la machine.

#![allow(clippy::cast_possible_truncation)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_core::{Family, Message, Param, Severity};
use ma_dash::RepRef;
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{
    ControlEvent, ControlOptions, DashControl, DashIndexes, IndexState, NET_CONNECTIONS,
    NetResolver, OttManifest, SidxError, open_dash_manifest,
};
use ma_open::{FsResolver, Location, Resolver};
use ma_testkit::bmff::{BoxBuf, SidxLeaf, sidx_tree, top_level};
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::http::{Fault, TestServer};
use ma_trace::covers;

struct Env {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    server: TestServer,
    dir: tempfile::TempDir,
    resolver: Arc<dyn Resolver>,
    indexes: DashIndexes,
}

fn env_at(dir: tempfile::TempDir) -> Env {
    let server = TestServer::start(dir.path().to_path_buf());
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        Arc::new(HttpClient::new(HttpConfig::default()).unwrap()),
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    ));
    Env {
        server,
        dir,
        resolver,
        indexes: DashIndexes::default(),
    }
}

fn env(spec: &DashSpec) -> Env {
    env_at(DashFixture::build(spec).dir)
}

fn corpus(name: &str) -> Env {
    env(&DashSpec::new(name))
}

fn edited(name: &str, edits: &[(&str, &str)]) -> DashSpec {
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

impl Env {
    fn manifest(&self) -> Arc<OttManifest> {
        open_dash_manifest(
            &Location::Url(self.server.url("/manifest.mpd")),
            &self.resolver,
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    fn run_on(&self, m: &OttManifest) -> Vec<ControlEvent> {
        let mut out = Vec::new();
        DashControl::run(
            m,
            &ControlOptions::default(),
            &self.indexes,
            &self.resolver,
            &AtomicBool::new(false),
            &mut |e| out.push(e),
        );
        out
    }

    /// Contrôle complet ; ses événements.
    fn run(&self) -> Vec<ControlEvent> {
        let events = self.run_on(&self.manifest());
        assert!(finished(&events), "{events:?}");
        events
    }

    /// Requêtes `method` sur `path`.
    fn count(&self, method: &str, path: &str) -> usize {
        self.server
            .requests()
            .iter()
            .filter(|(m, p, _)| m == method && p == path)
            .count()
    }
}

fn finished(events: &[ControlEvent]) -> bool {
    matches!(events.last(), Some(ControlEvent::Progress(p)) if *p >= 1.0)
}

fn messages(events: &[ControlEvent]) -> Vec<Message> {
    events
        .iter()
        .filter_map(|e| match e {
            ControlEvent::Message(m) => Some(m.clone()),
            _ => None,
        })
        .collect()
}

fn indexed(events: &[ControlEvent]) -> Vec<RepRef> {
    events
        .iter()
        .filter_map(|e| match e {
            ControlEvent::Indexed { rep, .. } => Some(*rep),
            _ => None,
        })
        .collect()
}

fn param<'m>(m: &'m Message, name: &str) -> Option<&'m Param> {
    m.params.iter().find(|(k, _)| *k == name).map(|(_, v)| v)
}

fn uint(m: &Message, name: &str) -> Option<u64> {
    match param(m, name) {
        Some(Param::UInt(n)) => Some(*n),
        _ => None,
    }
}

fn text<'m>(m: &'m Message, name: &str) -> Option<&'m str> {
    match param(m, name) {
        Some(Param::Text(t)) => Some(t),
        _ => None,
    }
}

fn with_id<'m>(msgs: &'m [Message], id: &str) -> Vec<&'m Message> {
    msgs.iter().filter(|m| m.id == id).collect()
}

/// Messages au-delà de l'information.
fn faults(msgs: &[Message]) -> Vec<&Message> {
    msgs.iter()
        .filter(|m| m.severity != Severity::Info)
        .collect()
}

/// [`faults`] d'un dossier de [`one_file`], sans ceux des inits : sans `moov`, ils sont dits
/// illisibles à bon droit, une fois pour chacune des `inits` premières variantes.
fn index_faults(msgs: &[Message], inits: usize) -> Vec<&Message> {
    let unreadable = with_id(msgs, "dash-init-unreadable");
    let mut said: Vec<_> = unreadable.iter().map(|m| uint(m, "variant")).collect();
    said.sort_unstable();
    assert_eq!(said, (0..inits as u64).map(Some).collect::<Vec<_>>());
    let mut all = faults(msgs);
    all.retain(|m| m.id != "dash-init-unreadable");
    all
}

/// Message de la variante `n` : l'ordre entre Representations dépend du premier index lu.
fn of_variant<'m>(msgs: &[&'m Message], n: u64) -> &'m Message {
    msgs.iter()
        .find(|m| uint(m, "variant") == Some(n))
        .expect("message de la variante")
}

/// Attend `cond` (au plus 20 s).
fn wait_until(cond: impl Fn() -> bool) {
    let t0 = Instant::now();
    while !cond() {
        assert!(
            t0.elapsed() < Duration::from_secs(20),
            "condition jamais vraie"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

// ------------------------------------------------------------------ joignabilité

#[covers("DASH.CHECK.05")]
#[test]
fn unreachable_segment_and_init() {
    let env = corpus("dash_faults");
    std::fs::remove_file(env.dir.path().join("init-1.m4s")).unwrap();
    let m = env.manifest();
    let msgs = messages(&env.run_on(&m));
    let seg = with_id(&msgs, "dash-segment-unreachable");
    assert_eq!(seg.len(), 1, "{msgs:#?}");
    let s = seg[0];
    assert_eq!((s.severity, s.family), (Severity::Error, Family::Dash));
    assert_eq!(s.sub_family, "Reachability");
    assert_eq!((uint(s, "segment"), uint(s, "variant")), (Some(3), Some(0)));
    assert_eq!(
        (text(s, "error"), uint(s, "status")),
        (Some("status"), Some(404))
    );
    assert!(text(s, "uri").unwrap().ends_with("/seg-0-3.m4s"));
    assert_eq!(
        text(s, "path"),
        Some("Period[0]/AdaptationSet[0]/Representation[0]")
    );
    let init = with_id(&msgs, "dash-init-unreachable");
    assert_eq!(init.len(), 1);
    assert_eq!(init[0].severity, Severity::Error);
    assert_eq!(uint(init[0], "variant"), Some(1));
    assert_eq!(uint(init[0], "status"), Some(404));
    assert!(text(init[0], "uri").unwrap().ends_with("/init-1.m4s"));
    // La Representation garde sa ligne et ses segments, sondés.
    assert_eq!((m.variants.len(), m.variants[1].segments), (2, 6));
    assert!(m.variants[1].error.is_none());
    assert_eq!(env.count("GET", "/seg-1-6.m4s"), 1);
    // Rendu audio : situé par `rendition`.
    let env = corpus("dash_template_number");
    std::fs::remove_file(env.dir.path().join("seg-2-4.m4s")).unwrap();
    let msgs = messages(&env.run());
    let seg = with_id(&msgs, "dash-segment-unreachable");
    assert_eq!(seg.len(), 1);
    assert_eq!(
        (uint(seg[0], "segment"), uint(seg[0], "rendition")),
        (Some(4), Some(0))
    );
    assert_eq!(param(seg[0], "variant"), None);
}

#[covers("DASH.CHECK.05")]
#[test]
fn at_most_four_connections() {
    let env = corpus("dash_template_number");
    let m = env.manifest();
    env.server
        .fault("*", Fault::Latency(Duration::from_millis(40)));
    assert!(finished(&env.run_on(&m)));
    assert_eq!(NET_CONNECTIONS, 4);
    assert_eq!(env.server.max_in_flight(), 4);
    // Chaque segment et chaque init, une fois : la lecture tient lieu de sondage.
    for rep in 0..3 {
        assert_eq!(env.count("GET", &format!("/init-{rep}.m4s")), 1);
        for k in 1..=6 {
            assert_eq!(env.count("GET", &format!("/seg-{rep}-{k}.m4s")), 1);
        }
    }
    let asked = env.server.requests();
    assert!(
        asked
            .iter()
            .all(|(m, p, _)| m != "HEAD" || p == "/manifest.mpd"),
        "{asked:?}"
    );
    assert_eq!(env.count("GET", "/manifest.mpd"), 1);
}

// ------------------------------------------------------------------ débit

#[covers("DASH.CHECK.09")]
#[test]
fn bandwidth_exceeded_first_segment() {
    let mut spec = DashSpec::new("dash_template_number");
    // Segment 2 au triple de sa taille.
    spec.inflate = vec![(("0".to_owned(), 2), 2 * 276_406)];
    let env = env(&spec);
    let msgs = messages(&env.run());
    let found = with_id(&msgs, "dash-bandwidth-exceeded");
    assert_eq!(found.len(), 1, "{msgs:#?}");
    let m = found[0];
    assert_eq!((m.severity, m.sub_family), (Severity::Warning, "Declared"));
    assert_eq!((uint(m, "segment"), uint(m, "variant")), (Some(2), Some(0)));
    assert_eq!(
        (uint(m, "declared"), uint(m, "buffer_ms")),
        (Some(1_000_000), Some(4_000))
    );
    // Livrés depuis le début du segment 1, le plus défavorable : 4 s et 4 s d'avance, donc 8 s
    // pour 8 bits par octet.
    let size = |env: &Env, k: u32| {
        let path = env.dir.path().join(format!("seg-0-{k}.m4s"));
        std::fs::metadata(path).unwrap().len()
    };
    let needed = size(&env, 1) + size(&env, 2);
    assert!(uint(m, "needed").unwrap().abs_diff(needed) <= 1, "{m:?}");

    // Taille que ni `Content-Length` ni `Content-Range` ne donnent : rien n'est vérifié, et c'est
    // dit.
    let env = corpus("dash_template_number");
    let m = env.manifest();
    env.server.fault("/seg-0-3.m4s", Fault::NoLength);
    env.server.fault("/seg-0-3.m4s", Fault::NoTotal);
    let msgs = messages(&env.run_on(&m));
    assert!(faults(&msgs).is_empty(), "{msgs:#?}");
    let un = with_id(&msgs, "dash-bandwidth-unchecked");
    assert_eq!(un.len(), 1);
    assert_eq!(
        (un[0].severity, un[0].sub_family),
        (Severity::Info, "Declared")
    );
    assert_eq!(text(un[0], "reason"), Some("size"));
    assert_eq!(
        (uint(un[0], "segment"), uint(un[0], "count")),
        (Some(3), Some(1))
    );
    assert_eq!(uint(un[0], "variant"), Some(0));
}

/// MPD propres du corpus (chaque adressage, TS, plusieurs Period) : débit moyen donné, aucun
/// avertissement.
#[covers("DASH.CHECK.09", "DASH.CHECK.05", "DASH.CHECK.04")]
#[test]
fn clean_corpus_has_no_warning() {
    for name in [
        "dash_template_number",
        "dash_template_time",
        "dash_timeline_number",
        "dash_list",
        "dash_single_file",
        "dash_events",
        "dash_ts",
        "dash_multiperiod",
        "dash_protected",
    ] {
        let env = corpus(name);
        let m = env.manifest();
        let msgs = messages(&env.run_on(&m));
        assert!(
            msgs.iter().all(|m| m.id == "dash-bandwidth-measured"),
            "{name} : {msgs:#?}"
        );
        assert_eq!(msgs.len(), m.variants.len() + m.renditions.len(), "{name}");
    }
    let msgs = messages(&corpus("dash_single_file").run());
    let bytes = std::fs::metadata(
        corpus("dash_single_file")
            .dir
            .path()
            .join("manifest-stream0.mp4"),
    )
    .unwrap()
    .len();
    // Débit des 12 s de segments, hors de l'init et de l'index (913 octets).
    let first = of_variant(&with_id(&msgs, "dash-bandwidth-measured"), 0);
    assert_eq!(uint(first, "measured"), Some((bytes - 913) * 8 / 12));
    assert_eq!(uint(first, "declared"), Some(1_000_000));
}

// ------------------------------------------------------------------ durées

/// Double la durée de la 1re référence du `sidx` en tête du segment `path`.
fn double_duration(path: &Path) {
    let mut b = std::fs::read(path).unwrap();
    let t = top_level(&b)
        .into_iter()
        .find(|t| t.1 == *b"sidx")
        .expect("sidx du segment");
    let times = if b[t.0 + 8] == 0 { 8 } else { 16 };
    let at = t.0 + 20 + times + 4 + 4;
    let d = u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
    b[at..at + 4].copy_from_slice(&(2 * d).to_be_bytes());
    std::fs::write(path, b).unwrap();
}

#[covers("DASH.CHECK.04")]
#[test]
fn duration_rules_measured() {
    // Segment 2 deux fois plus long que `@duration` ; la somme ne s'écarte que d'un segment.
    let env = corpus("dash_template_number");
    double_duration(&env.dir.path().join("seg-0-2.m4s"));
    let msgs = messages(&env.run());
    let found = faults(&msgs);
    assert_eq!(found.len(), 1, "{msgs:#?}");
    let m = found[0];
    assert_eq!(m.id, "dash-segment-duration-deviation");
    assert_eq!(
        (m.severity, m.sub_family),
        (Severity::Warning, "Addressing")
    );
    assert_eq!((uint(m, "segment"), uint(m, "variant")), (Some(2), Some(0)));
    assert_eq!(
        (uint(m, "ms"), uint(m, "declared_ms")),
        (Some(4_000), Some(2_000))
    );
    // Le dernier n'est pas jugé.
    let env = corpus("dash_template_number");
    double_duration(&env.dir.path().join("seg-0-6.m4s"));
    assert_eq!(faults(&messages(&env.run())).len(), 0);

    // Somme des durées du `sidx` (12 s) contre une Period plus longue, puis plus courte.
    for (period, ms) in [("PT20.0S", 20_000), ("PT6.0S", 6_000)] {
        let msgs = messages(
            &env_edited(&[(
                r#"mediaPresentationDuration="PT12.0S""#,
                &format!(r#"mediaPresentationDuration="{period}""#),
            )])
            .run(),
        );
        let found = with_id(&msgs, "dash-representation-duration-mismatch");
        assert_eq!(found.len(), 3, "{msgs:#?}");
        let first = of_variant(&found, 0);
        assert_eq!(faults(&msgs).len(), 3);
        assert_eq!(
            (first.severity, first.sub_family),
            (Severity::Warning, "Addressing")
        );
        assert_eq!(
            (uint(first, "ms"), uint(first, "period_ms")),
            (Some(12_000), Some(ms))
        );
    }
}

/// (`ms`, `period_ms`) des durées signalées d'un direct publié à `at`, décrit par un `sidx` de
/// 12 s dans une Period de 20 s, suivie de `next`.
fn live_index(at: &str, next: &str) -> Vec<(Option<u64>, Option<u64>)> {
    let live = format!(
        r#"type="dynamic" availabilityStartTime="2026-01-01T00:00:00Z" publishTime="{at}""#
    );
    let duration = if next.is_empty() {
        "PT20.0S"
    } else {
        "PT22.0S"
    };
    let msgs = messages(
        &env_edited(&[
            (r#"type="static""#, &live),
            (
                r#"mediaPresentationDuration="PT12.0S""#,
                &format!(r#"mediaPresentationDuration="{duration}""#),
            ),
            ("</Period>", &format!("</Period>{next}")),
        ])
        .run(),
    );
    with_id(&msgs, "dash-representation-duration-mismatch")
        .iter()
        .map(|m| (uint(m, "ms"), uint(m, "period_ms")))
        .collect()
}

/// Period suivante d'un segment.
const NEXT: &str = r#"<Period id="1" start="PT20S"><AdaptationSet contentType="video" mimeType="video/mp4"><Representation id="n" bandwidth="1000"><SegmentList duration="2"><SegmentURL media="n-1.m4s"/></SegmentList></Representation></AdaptationSet></Period>"#;

/// Period finie et suivie d'une Period qui a un segment : le `sidx` trop court est signalé.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn live_index_is_judged_once_its_period_is_closed() {
    let one = (Some(12_000), Some(20_000));
    assert_eq!(live_index("2026-01-01T00:00:21Z", NEXT), [one, one, one]);
}

/// Publiée avant la fin de la Period : rien.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn live_index_of_an_open_period_is_not_judged() {
    assert_eq!(live_index("2026-01-01T00:00:19Z", NEXT), []);
}

/// Aucune Period suivante : rien ne prouve que la dernière est close.
#[covers("DASH.CHECK.04", "DASH.LIVE.01")]
#[test]
fn live_index_of_the_last_period_is_not_judged() {
    assert_eq!(live_index("2026-01-01T00:00:21Z", ""), []);
}

fn env_edited(edits: &[(&str, &str)]) -> Env {
    env(&edited("dash_single_file", edits))
}

/// Somme mesurée d'un modèle à `@duration`, dite une seule fois : chaque segment double.
#[covers("DASH.CHECK.04")]
#[test]
fn template_measured_sum() {
    let env = corpus("dash_template_number");
    for k in 1..=6 {
        double_duration(&env.dir.path().join(format!("seg-1-{k}.m4s")));
    }
    let msgs = messages(&env.run());
    let found: Vec<_> = faults(&msgs)
        .iter()
        .map(|m| (m.id, uint(m, "variant")))
        .collect();
    assert_eq!(
        found,
        [
            ("dash-segment-duration-deviation", Some(1)),
            ("dash-representation-duration-mismatch", Some(1)),
        ]
    );
}

// ------------------------------------------------------------------ sidx

/// Dossier d'un fichier `media.mp4` (init de 24 octets, `index` et ses données), décrit par les
/// Period `periods` : (durée en secondes, décalage en ticks à 90 kHz, nombre de Representations).
fn one_file(index: &[u8], periods: &[(&str, u64, usize)]) -> Env {
    use std::fmt::Write as _;
    let dir = tempfile::tempdir().unwrap();
    let mut ftyp = BoxBuf::new(*b"ftyp");
    ftyp.bytes(b"iso6").u32(0).bytes(b"iso6dash");
    let mut file = ftyp.finish();
    let init = file.len();
    file.extend_from_slice(index);
    std::fs::write(dir.path().join("media.mp4"), &file).unwrap();
    let end = init + top_level(index)[0].2 - 1;
    let mut mpd = r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011" minBufferTime="PT2S">"#
        .to_owned();
    for (duration, offset, reps) in periods {
        write!(
            mpd,
            r#"<Period duration="PT{duration}S"><AdaptationSet contentType="video" mimeType="video/mp4">"#
        )
        .unwrap();
        for r in 0..*reps {
            write!(mpd, r#"<Representation id="{r}" codecs="avc1.64001e" bandwidth="1000000" width="64" height="64"><BaseURL>media.mp4</BaseURL><SegmentBase timescale="90000" presentationTimeOffset="{offset}" indexRange="{init}-{end}"><Initialization range="0-{}"/></SegmentBase></Representation>"#, init - 1).unwrap();
        }
        mpd.push_str("</AdaptationSet></Period>");
    }
    mpd.push_str("</MPD>");
    std::fs::write(dir.path().join("manifest.mpd"), mpd).unwrap();
    env_at(dir)
}

fn leaves(n: usize) -> Vec<SidxLeaf> {
    vec![
        SidxLeaf {
            size: 1000,
            duration: 90_000,
            sap_type: 1,
        };
        n
    ]
}

#[covers("DASH.SEG.04", "DASH.CHECK.05")]
#[test]
fn sidx_read_in_background() {
    let env = corpus("dash_single_file");
    let m = env.manifest();
    let d = m.dash().unwrap();
    // Rien n'est lu à l'ouverture que le MPD : les segments sont à lire.
    let opening = env.server.requests();
    assert!(opening.iter().all(|(_, p, _)| p == "/manifest.mpd"));
    let reps = [d.variant_reps[0], d.variant_reps[1], d.rendition_reps[0]];
    assert!(
        reps.iter()
            .all(|r| env.indexes.state(*r) == IndexState::ToRead)
    );
    let mut events = Vec::new();
    DashControl::run(
        &m,
        &ControlOptions::default(),
        &env.indexes,
        &env.resolver,
        &AtomicBool::new(false),
        &mut |e| {
            if let ControlEvent::Indexed { rep, index } = &e {
                let id = m.dash().unwrap().rep(*rep).id.clone().unwrap();
                assert_eq!(env.count("HEAD", &format!("/manifest-stream{id}.mp4")), 0);
                assert_ne!(index.segments.len(), 0);
                assert_eq!(env.indexes.state(*rep), IndexState::Read(Arc::clone(index)));
            }
            events.push(e);
        },
    );
    assert!(finished(&events));
    let mut got = indexed(&events);
    got.sort_by_key(|r| (r.set, r.rep));
    assert_eq!(got, reps);
    // Fichier sondé une fois ; index et init lus une fois, comme la tête de chacun des 6
    // sous-segments vidéo.
    for (id, gets) in [(0, 8), (1, 8), (2, 2)] {
        let path = format!("/manifest-stream{id}.mp4");
        assert_eq!(
            (env.count("HEAD", &path), env.count("GET", &path)),
            (1, gets)
        );
    }
    // La reconstitution (vide) finit avant toute lecture.
    let first = |f: &dyn Fn(&ControlEvent) -> bool| events.iter().position(f).unwrap();
    assert!(
        first(&|e| matches!(e, ControlEvent::ReconstructionDone))
            < first(&|e| matches!(e, ControlEvent::Indexed { .. }))
    );
    // Index déjà lus dans la session : rendus sans requête d'index.
    let before = env.server.requests().len();
    let again = env.run_on(&m);
    assert_eq!(indexed(&again).len(), 3);
    let new = env.server.requests().split_off(before);
    let index = ["bytes=801-912", "bytes=732-855"];
    assert_eq!(new.len(), 3 + 3 + 2 * 6, "{new:?}");
    assert!(
        new.iter()
            .all(|(_, _, r)| r.as_deref().is_none_or(|r| !index.contains(&r))),
        "{new:?}"
    );
}

/// `indexRange` qui ne tombe pas sur un `sidx` : erreur, ligne gardée, les autres contrôlées ;
/// fichier absent : `dash-index-unreachable`, une fois, sans second message pour ses segments.
#[covers("DASH.SEG.04")]
#[test]
fn unreadable_index_keeps_the_representation() {
    let env = env_edited(&[(r#"indexRange="801-912""#, r#"indexRange="0-100""#)]);
    let m = env.manifest();
    let r = m.dash().unwrap().variant_reps[0];
    let events = env.run_on(&m);
    let msgs = messages(&events);
    let found = faults(&msgs);
    assert_eq!(found.len(), 1, "{msgs:#?}");
    assert_eq!(found[0].id, "dash-index-range-invalid");
    assert_eq!(found[0].severity, Severity::Error);
    assert_eq!(uint(found[0], "variant"), Some(0));
    assert_eq!(
        env.indexes.state(r),
        IndexState::Failed(SidxError::IndexRangeInvalid)
    );
    assert_eq!(indexed(&events).len(), 2);
    assert_eq!(m.variants.len(), 2);
    assert!(m.variants[0].error.is_none());
    assert_eq!(env.count("HEAD", "/manifest-stream0.mp4"), 1);

    let env = corpus("dash_single_file");
    std::fs::remove_file(env.dir.path().join("manifest-stream1.mp4")).unwrap();
    let msgs = messages(&env.run());
    let found = faults(&msgs);
    assert_eq!(found.len(), 1, "{msgs:#?}");
    assert_eq!(found[0].id, "dash-index-unreachable");
    assert_eq!(
        (uint(found[0], "variant"), uint(found[0], "status")),
        (Some(1), Some(404))
    );
}

/// Fichier `SegmentBase` absent : l'init que le MPD place ailleurs est lu quand même.
#[covers("DASH.CHECK.05")]
#[test]
fn an_outside_init_is_probed_without_its_file() {
    let env = env_edited(&[(r#"indexRange="801-912""#, r#"indexRange="801-912" x="""#)]);
    let path = env.dir.path().join("manifest.mpd");
    let mpd = std::fs::read_to_string(&path).unwrap();
    let from = mpd.find("<Initialization").unwrap();
    let to = from + mpd[from..].find("/>").unwrap();
    let mpd = format!(
        r#"{}<Initialization sourceURL="gone.mp4"{}"#,
        &mpd[..from],
        &mpd[to..]
    );
    std::fs::write(path, mpd).unwrap();
    std::fs::remove_file(env.dir.path().join("manifest-stream0.mp4")).unwrap();
    let msgs = messages(&env.run());
    let mut ids: Vec<_> = faults(&msgs).iter().map(|m| m.id).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["dash-index-unreachable", "dash-init-unreachable"]);
}

/// Fichier plus court que ce que dit son `sidx` : segment au-delà de la fin.
#[covers("DASH.CHECK.05")]
#[test]
fn truncated_single_file() {
    let env = corpus("dash_single_file");
    let path = env.dir.path().join("manifest-stream0.mp4");
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_len(1_500_000).unwrap();
    let msgs = messages(&env.run());
    let found = faults(&msgs);
    assert_eq!(found.len(), 1, "{msgs:#?}");
    assert_eq!(found[0].id, "dash-segment-unreachable");
    assert_eq!(
        (uint(found[0], "segment"), uint(found[0], "variant")),
        (Some(5), Some(0))
    );
    assert_eq!(text(found[0], "error"), Some("protocol"));
}

/// Un fichier pour deux Period qui coupent un segment, et pour deux Representations : un index et
/// un sondage, chaque Representation servie, ni durée ni débit fautifs ; le constat du `sidx` rendu
/// une fois par Representation, même repris de la session.
#[covers("DASH.SEG.04", "DASH.CHECK.04")]
#[test]
fn shared_index_reported_once_per_representation() {
    let index = sidx_tree(1, 90_000, 0, &[leaves(3), Vec::new(), leaves(3)]);
    let env = one_file(&index, &[("2.5", 0, 2), ("3.5", 225_000, 1)]);
    let m = env.manifest();
    for run in 1..=2 {
        let events = env.run_on(&m);
        assert!(finished(&events));
        assert_eq!(indexed(&events).len(), 3);
        let msgs = messages(&events);
        let mut empty: Vec<_> = with_id(&msgs, "dash-sidx-empty-child")
            .iter()
            .map(|m| uint(m, "variant").unwrap())
            .collect();
        empty.sort_unstable();
        assert_eq!(empty, [0, 1, 2], "{msgs:#?}");
        assert_eq!(index_faults(&msgs, 3).len(), 3);
        assert_eq!(with_id(&msgs, "dash-bandwidth-unchecked").len(), 0);
        assert_eq!(env.count("HEAD", "/media.mp4"), run);
    }
    let gets = env.count("GET", "/media.mp4");
    // `sidx` de tête, puis ses fils : une seule lecture de l'index.
    let tops = env
        .server
        .requests()
        .iter()
        .filter(|(_, p, r)| {
            p == "/media.mp4" && r.as_deref().is_some_and(|r| r.starts_with("bytes=24-"))
        })
        .count();
    assert_eq!(tops, 1, "{gets} lectures");
}

/// Clés d'index différentes sur `media.mp4` (un init par Representation).
const KEYS: usize = 24;
/// Tâches en vol au plus : index lancés avant que le sondage du fichier commence.
const IN_FLIGHT: usize = 2 * NET_CONNECTIONS;

/// [`KEYS`] variantes sur `media.mp4`, chacune avec sa clé d'index, puis une sur `other.mp4`.
fn many_keys() -> Env {
    use std::fmt::Write as _;
    let index = sidx_tree(1, 90_000, 0, &[leaves(6)]);
    let env = one_file(&index, &[("6", 0, 1)]);
    let at = |n: &str| env.dir.path().join(n);
    std::fs::copy(at("media.mp4"), at("other.mp4")).unwrap();
    let mpd = std::fs::read_to_string(at("manifest.mpd")).unwrap();
    let from = mpd.find("<Representation").unwrap();
    let to = mpd.find("</AdaptationSet>").unwrap();
    let rep = &mpd[from..to];
    let mut all = String::new();
    for k in 0..KEYS {
        let range = format!(r#"range="0-{k}""#);
        let one = rep.replace(r#"range="0-23""#, &range);
        assert!(one.contains(&range));
        write!(all, "{}", one.replace(r#"id="0""#, &format!(r#"id="{k}""#))).unwrap();
    }
    all += &rep
        .replace("media.mp4", "other.mp4")
        .replace(r#"id="0""#, r#"id="other""#);
    std::fs::write(at("manifest.mpd"), mpd.replace(rep, &all)).unwrap();
    env
}

/// Lance le contrôle ; `act` agit quand l'autre fichier est sondé, et rend l'instant de son
/// action. Rend les événements, le nombre d'index de `media.mp4` rendus avant `act`, et le temps
/// mis à rendre la main après elle.
fn act_once_other_is_probed(
    env: &Env,
    m: &OttManifest,
    cancel: &AtomicBool,
    act: impl Fn() + Sync,
) -> (Vec<ControlEvent>, usize, Duration) {
    let other = m.dash().unwrap().variant_reps[KEYS];
    let read = std::sync::atomic::AtomicUsize::new(0);
    let mut events = Vec::new();
    let (before, late) = std::thread::scope(|s| {
        let raiser = s.spawn(|| {
            wait_until(|| env.count("HEAD", "/other.mp4") == 1);
            let before = read.load(Ordering::SeqCst);
            act();
            (before, Instant::now())
        });
        DashControl::run(
            m,
            &ControlOptions::default(),
            &env.indexes,
            &env.resolver,
            cancel,
            &mut |e| {
                if matches!(&e, ControlEvent::Indexed { rep, .. } if *rep != other) {
                    read.fetch_add(1, Ordering::SeqCst);
                }
                events.push(e);
            },
        );
        let done = Instant::now();
        let (before, at) = raiser.join().unwrap();
        (before, done.saturating_duration_since(at))
    });
    (events, before, late)
}

/// Fichier au `HEAD` figé, lu par beaucoup de clés d'index : ses autres index attendent au lieu de
/// s'accumuler en mémoire, un autre fichier avance, l'annulation reste immédiate.
#[covers("DASH.SEG.04", "DASH.CHECK.12")]
#[test]
fn frozen_file_does_not_pile_up_indexes() {
    let env = many_keys();
    let m = env.manifest();
    env.server
        .fault("/media.mp4", Fault::OnHead(Box::new(Fault::Stall)));
    let cancel = AtomicBool::new(false);
    let (events, _, late) =
        act_once_other_is_probed(&env, &m, &cancel, || cancel.store(true, Ordering::SeqCst));
    assert!(late < Duration::from_millis(500), "{late:?}");
    assert!(!finished(&events));
    let read = indexed(&events);
    assert!(read.contains(&m.dash().unwrap().variant_reps[KEYS]));
    // Rendus et demandés : ceux qui étaient en vol quand le sondage a commencé.
    assert!((2..=IN_FLIGHT + 1).contains(&read.len()), "{}", read.len());
    let asked = env.server.requests();
    let asked = asked.iter().filter(|(_, p, r)| {
        p == "/media.mp4" && r.as_deref().is_some_and(|r| r.starts_with("bytes=24-"))
    });
    assert!(asked.count() <= IN_FLIGHT);
}

/// Même fichier, dont le `HEAD` finit par répondre : les index en attente sont lus, chaque
/// Representation est jugée ; de même s'il échoue, avec son message.
#[covers("DASH.SEG.04", "DASH.CHECK.05", "DASH.CHECK.12")]
#[test]
fn waiting_indexes_resume_after_the_probe() {
    for missing in [false, true] {
        let env = many_keys();
        let m = env.manifest();
        let head = |f| env.server.fault("/media.mp4", Fault::OnHead(Box::new(f)));
        head(Fault::Hold);
        let cancel = AtomicBool::new(false);
        let (events, before, _) = act_once_other_is_probed(&env, &m, &cancel, || {
            // Posée avant la levée : la requête retenue est servie avec elle.
            if missing {
                std::fs::remove_file(env.dir.path().join("media.mp4")).unwrap();
            }
            env.server.clear_faults("/media.mp4");
        });
        assert!((1..=IN_FLIGHT).contains(&before), "{before}");
        assert!(finished(&events), "{events:?}");
        let msgs = messages(&events);
        assert_eq!(env.count("HEAD", "/other.mp4"), 1);
        if missing {
            // Index lus : segment injoignable ; les autres : index injoignable. Une fois chacune.
            let read = indexed(&events).len() - 1;
            let lost = with_id(&msgs, "dash-segment-unreachable").len();
            let unread = with_id(&msgs, "dash-index-unreachable").len();
            assert_eq!((lost, unread), (read, KEYS - read), "{msgs:#?}");
        } else {
            assert_eq!(env.count("HEAD", "/media.mp4"), 1);
            assert_eq!(indexed(&events).len(), KEYS + 1);
            assert!(index_faults(&msgs, KEYS + 1).is_empty(), "{msgs:#?}");
            assert_eq!(with_id(&msgs, "dash-bandwidth-measured").len(), KEYS + 1);
        }
    }
}

/// Index au-delà de la mémoire de la session : lu et contrôlé, pas gardé, et c'est dit.
#[covers("DASH.SEG.04")]
#[test]
fn index_beyond_the_session_bound_is_said() {
    let mut env = corpus("dash_single_file");
    env.indexes = DashIndexes::with_limit(0);
    let m = env.manifest();
    let events = env.run_on(&m);
    let msgs = messages(&events);
    let found = with_id(&msgs, "dash-index-not-kept");
    assert_eq!(found.len(), 3, "{msgs:#?}");
    assert_eq!(
        (found[0].severity, uint(found[0], "limit")),
        (Severity::Info, Some(0))
    );
    assert_eq!(indexed(&events).len(), 3);
    assert_eq!(with_id(&msgs, "dash-bandwidth-measured").len(), 3);
    let r = m.dash().unwrap().variant_reps[0];
    assert_eq!(env.indexes.state(r), IndexState::NotKept);
}

/// Un index figé n'en retient pas d'autres.
#[covers("DASH.SEG.04", "DASH.CHECK.12")]
#[test]
fn slow_index_does_not_block_the_others() {
    let env = corpus("dash_single_file");
    let m = env.manifest();
    env.server.fault("/manifest-stream0.mp4", Fault::Stall);
    let cancel = AtomicBool::new(false);
    let mut got = Vec::new();
    let mut msgs = Vec::new();
    DashControl::run(
        &m,
        &ControlOptions::default(),
        &env.indexes,
        &env.resolver,
        &cancel,
        &mut |e| match e {
            ControlEvent::Indexed { rep, .. } => {
                got.push(rep);
                if got.len() == 2 {
                    cancel.store(true, Ordering::SeqCst);
                }
            }
            ControlEvent::Message(m) => msgs.push(m),
            _ => {}
        },
    );
    assert_eq!(got.len(), 2);
    assert!(!got.contains(&m.dash().unwrap().variant_reps[0]));
    assert!(faults(&msgs).is_empty(), "{msgs:#?}");
}

// ------------------------------------------------------------------ tâche de fond

#[covers("DASH.CHECK.12", "NET.CANCEL.01")]
#[test]
fn cancel_partial_results() {
    let env = corpus("dash_template_number");
    std::fs::remove_file(env.dir.path().join("init-0.m4s")).unwrap();
    for rep in 0..3 {
        for k in 1..=6 {
            env.server
                .fault(&format!("/seg-{rep}-{k}.m4s"), Fault::Stall);
        }
    }
    let m = env.manifest();
    // Jeton propre au contrôle (celui du résolveur n'est pas levé), levé quand le message de
    // l'init est rendu et que les quatre connexions sont figées.
    let cancel = AtomicBool::new(false);
    let seen = AtomicBool::new(false);
    let mut events = Vec::new();
    let late = std::thread::scope(|s| {
        let raiser = s.spawn(|| {
            let stalled = || {
                env.server
                    .requests()
                    .iter()
                    .filter(|(_, p, _)| p.starts_with("/seg-"))
                    .count()
                    >= NET_CONNECTIONS
            };
            wait_until(|| seen.load(Ordering::SeqCst) && stalled());
            cancel.store(true, Ordering::SeqCst);
            Instant::now()
        });
        DashControl::run(
            &m,
            &ControlOptions::default(),
            &env.indexes,
            &env.resolver,
            &cancel,
            &mut |e| {
                if matches!(&e, ControlEvent::Message(_)) {
                    seen.store(true, Ordering::SeqCst);
                }
                events.push(e);
            },
        );
        let done = Instant::now();
        done.saturating_duration_since(raiser.join().unwrap())
    });
    assert!(late < Duration::from_millis(500), "{late:?}");
    let msgs = messages(&events);
    assert_eq!(msgs.len(), 1, "{msgs:#?}");
    assert_eq!(msgs[0].id, "dash-init-unreachable");
    assert!(!finished(&events));
}

#[covers("DASH.CHECK.12")]
#[test]
fn progress_is_monotonic() {
    for name in ["dash_faults", "dash_single_file"] {
        let events = corpus(name).run();
        let p: Vec<f32> = events
            .iter()
            .filter_map(|e| match e {
                ControlEvent::Progress(p) => Some(*p),
                _ => None,
            })
            .collect();
        assert!(p.len() >= 4, "{p:?}");
        assert_eq!((p.first(), p.last()), (Some(&0.0), Some(&1.0)));
        assert!(p.windows(2).all(|w| w[0] < w[1]), "{p:?}");
    }
}

/// `only` : une variante seule, dont l'index sert aussi une autre Period (pas d'écart de durée).
#[covers("DASH.CHECK.12", "DASH.CHECK.04")]
#[test]
fn one_variant_only() {
    let only = |env: &Env, n: u32| {
        let opts = ControlOptions {
            only: Some(n),
            ..ControlOptions::default()
        };
        let mut out = Vec::new();
        DashControl::run(
            &env.manifest(),
            &opts,
            &env.indexes,
            &env.resolver,
            &AtomicBool::new(false),
            &mut |e| out.push(e),
        );
        assert!(finished(&out));
        out
    };
    let env = corpus("dash_template_number");
    let _ = only(&env, 1);
    let paths = env.server.requests();
    let mut other = paths.iter().filter(|(_, p, _)| p != "/manifest.mpd");
    assert!(other.clone().count() >= 7);
    assert!(other.all(|(_, p, _)| p.contains("-1")), "{paths:?}");

    let index = sidx_tree(1, 90_000, 0, &[leaves(8)]);
    let env = one_file(&index, &[("4", 0, 1), ("4", 360_000, 1)]);
    let events = only(&env, 0);
    assert_eq!(indexed(&events).len(), 1);
    let msgs = messages(&events);
    assert!(index_faults(&msgs, 1).is_empty(), "{msgs:#?}");
}

/// Une Representation dont tous les segments manquent n'use pas les messages d'une autre : chacune
/// dit ses défauts, puis ce qu'elle tait.
#[covers("DASH.CHECK.05", "DASH.CHECK.12")]
#[test]
fn a_flood_does_not_silence_another_representation() {
    const EACH: u64 = 1_010;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("manifest.mpd"),
        format!(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" profiles="urn:mpeg:dash:profile:isoff-live:2011" minBufferTime="PT2S" mediaPresentationDuration="PT{EACH}S"><Period><AdaptationSet contentType="video" mimeType="video/mp4"><SegmentTemplate media="$RepresentationID$-$Number$.m4s" duration="1"/><Representation id="a" bandwidth="1000"/><Representation id="b" bandwidth="2000"/></AdaptationSet></Period></MPD>"#
        ),
    )
    .unwrap();
    let env = env_at(dir);
    let msgs = messages(&env.run());
    let of = |id, n| {
        let all = with_id(&msgs, id);
        all.into_iter()
            .filter(|m| uint(m, "variant") == Some(n))
            .collect::<Vec<_>>()
    };
    let said = [0, 1].map(|n| of("dash-segment-unreachable", n).len());
    assert_eq!(said, [1_000; 2]);
    for n in 0..2 {
        let capped = of("dash-findings-capped", n);
        assert_eq!(capped.len(), 1, "{n}");
        assert_eq!(capped[0].severity, Severity::Error);
        assert_eq!(text(capped[0], "message"), Some("dash-segment-unreachable"));
        assert_eq!(uint(capped[0], "omitted"), Some(EACH - 1_000));
    }
}

/// Plus de segments que la borne du contrôle : dit avant tout sondage.
#[covers("DASH.CHECK.05")]
#[test]
fn too_many_segments_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let reps = (0..12).fold(String::new(), |mut all, k| {
        use std::fmt::Write as _;
        write!(all, r#"<Representation id="{k}" codecs="avc1.64001e" bandwidth="{k}000" width="64" height="64"/>"#).unwrap();
        all
    });
    std::fs::write(
        dir.path().join("manifest.mpd"),
        format!(
            r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" profiles="urn:mpeg:dash:profile:isoff-live:2011" minBufferTime="PT2S" mediaPresentationDuration="PT200000S">
<Period><AdaptationSet contentType="video" mimeType="video/mp4"><SegmentTemplate media="$RepresentationID$-$Number$.m4s" duration="1"/>{reps}</AdaptationSet></Period></MPD>"#
        ),
    )
    .unwrap();
    let env = env_at(dir);
    let m = env.manifest();
    let each = u64::from(m.variants[0].segments);
    let cancel = AtomicBool::new(false);
    let mut msgs = Vec::new();
    DashControl::run(
        &m,
        &ControlOptions::default(),
        &env.indexes,
        &env.resolver,
        &cancel,
        &mut |e| {
            if let ControlEvent::Message(m) = e {
                cancel.store(true, Ordering::SeqCst);
                msgs.push(m);
            }
        },
    );
    assert_eq!(msgs.len(), 1, "{msgs:#?}");
    let c = &msgs[0];
    assert_eq!(
        (c.id, c.severity),
        ("dash-control-capped", Severity::Warning)
    );
    assert_eq!(text(c, "what"), Some("segments"));
    assert_eq!(uint(c, "limit"), Some(1_000_000));
    assert_eq!(uint(c, "skipped"), Some(12 - 1_000_000 / each));
    assert!(
        env.server
            .requests()
            .iter()
            .all(|(_, p, _)| p == "/manifest.mpd")
    );
}

/// R7 : un contrôle DASH ne dit rien de HLS.
#[covers("DASH.CHECK.12")]
#[test]
fn no_hls_message_in_dash_control() {
    let msgs = messages(&corpus("dash_faults").run());
    assert_ne!(msgs.len(), 0);
    for m in &msgs {
        assert!(m.id.starts_with("dash-"), "{}", m.id);
        assert_eq!(m.family, Family::Dash, "{}", m.id);
        assert!(ma_dash::sub::ALL.contains(&m.sub_family), "{}", m.id);
    }
}

/// La variante à analyser passe devant : son index est parmi les premières tâches de la file, alors
/// qu'il est le dernier du MPD. Le serveur retient chaque réponse : les requêtes reçues avant la
/// levée sont celles des [`NET_CONNECTIONS`] premières tâches, dans un ordre quelconque.
#[covers("DASH.SEG.04")]
#[test]
fn first_variant_is_read_first() {
    const FILES: [&str; 2] = ["/media.mp4", "/other.mp4"];
    for first in [None, Some(KEYS as u32)] {
        let env = many_keys();
        let m = env.manifest();
        let before = env.server.requests().len();
        for f in FILES {
            env.server.fault(f, Fault::Hold);
        }
        let opts = ControlOptions {
            first,
            ..ControlOptions::default()
        };
        let mut events = Vec::new();
        let held = std::thread::scope(|s| {
            let release = s.spawn(|| {
                wait_until(|| env.server.requests().len() >= before + NET_CONNECTIONS);
                let held = env.server.requests().split_off(before);
                for f in FILES {
                    env.server.clear_faults(f);
                }
                held
            });
            DashControl::run(
                &m,
                &opts,
                &env.indexes,
                &env.resolver,
                &AtomicBool::new(false),
                &mut |e| events.push(e),
            );
            release.join().unwrap()
        });
        assert_eq!(held.len(), NET_CONNECTIONS, "{held:?}");
        let asked = held.iter().any(|(_, p, _)| p == "/other.mp4");
        assert_eq!(asked, first.is_some(), "{held:?}");
        // Tous les index du MPD sont lus dans les deux cas.
        assert!(finished(&events));
        assert_eq!(indexed(&events).len(), KEYS + 1);
    }
}
