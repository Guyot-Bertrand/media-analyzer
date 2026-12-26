//! Fenêtre et reconstitution d'un MPD dynamique (`DashControl`, `DASH.RECON.01`, `DASH.LIVE.01`)
//! contre le serveur de test local, à une heure fixée. Aucune requête ne sort de la machine.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ma_core::{Message, Param, Severity};
use ma_dash::{DateTime, RepRef, parse_datetime};
use ma_io::{IoError, Source};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{
    ControlEvent, ControlOptions, DashClock, DashControl, DashIndexes, DashSeg, NET_CONNECTIONS,
    NetResolver, OttManifest, Reconstructed, SegmentOrigin, SegmentPlan, SegmentRow, UriPattern,
    live_window, open_dash_manifest, template_pattern,
};
use ma_open::{
    FsResolver, Location, MediaFile, OpenOptions, Registry, Resolver, VariantInput, VariantRef,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, StoredMessage, Workspace};
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::http::{Fault, TestServer};
use ma_trace::covers;

/// Horloge arrêtée, qui compte ses lectures.
struct Fixed(DateTime, Mutex<u32>);

impl DashClock for Fixed {
    fn now(&self) -> DateTime {
        *self.1.lock().unwrap() += 1;
        self.0
    }
}

fn at(now: &str) -> Fixed {
    Fixed(parse_datetime(now).unwrap(), Mutex::new(0))
}

/// Horloge qui donne `.0` à la 1re lecture, `.1` ensuite.
struct Moved(DateTime, DateTime, AtomicBool);

impl DashClock for Moved {
    fn now(&self) -> DateTime {
        if self.2.swap(true, Ordering::SeqCst) {
            self.1
        } else {
            self.0
        }
    }
}

struct Env {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    server: TestServer,
    dir: tempfile::TempDir,
    resolver: Arc<dyn Resolver>,
    indexes: Arc<DashIndexes>,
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
        indexes: Arc::default(),
    }
}

/// Fixture de `name`, textes `edits` du MPD remplacés partout.
fn edited(name: &str, edits: &[(&str, &str)]) -> Env {
    let dir = DashFixture::build(&DashSpec::new(name)).dir;
    let path = dir.path().join("manifest.mpd");
    let mut text = std::fs::read_to_string(&path).unwrap();
    for (from, to) in edits {
        assert!(text.contains(from), "« {from} » introuvable");
        text = text.replace(from, to);
    }
    std::fs::write(path, text).unwrap();
    env_at(dir)
}

/// `dash_template_number` (6 segments de 2 s, `$Number$` et `@duration`) en direct depuis
/// 2026-01-01T00:00:00Z, `timeShiftBufferDepth` de 4 s, Period sans durée ; puis `edits`.
fn live_number(edits: &[(&str, &str)]) -> Env {
    let mut all = vec![
        (
            r#"type="static""#,
            r#"type="dynamic" availabilityStartTime="2026-01-01T00:00:00Z" timeShiftBufferDepth="PT4S""#,
        ),
        (r#"mediaPresentationDuration="PT12.0S""#, ""),
    ];
    all.extend(edits);
    edited("dash_template_number", &all)
}

/// Dossier d'un seul MPD de corps `body`, dynamique, d'attributs `attrs`.
fn inline(attrs: &str, body: &str) -> Env {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("manifest.mpd"),
        format!(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="dynamic" availabilityStartTime="2026-01-01T00:00:00Z" profiles="urn:mpeg:dash:profile:isoff-live:2011" minBufferTime="PT2S" {attrs}>{body}</MPD>"#
        ),
    )
    .unwrap();
    env_at(dir)
}

/// Period (`attrs`) d'une vidéo `v` d'adressage `info`.
fn period(attrs: &str, info: &str) -> String {
    format!(
        r#"<Period {attrs}><AdaptationSet contentType="video" mimeType="video/mp4"><Representation id="v" bandwidth="1000">{info}</Representation></AdaptationSet></Period>"#
    )
}

fn timeline(media: &str, start: u64, s: &str) -> String {
    format!(
        r#"<SegmentTemplate timescale="90000" media="{media}" startNumber="{start}"><SegmentTimeline>{s}</SegmentTimeline></SegmentTemplate>"#
    )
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

    fn run_with(&self, clock: &dyn DashClock, opts: &ControlOptions) -> Vec<ControlEvent> {
        let mut out = Vec::new();
        DashControl::run_at(
            &self.manifest(),
            opts,
            &self.indexes,
            &self.resolver,
            &AtomicBool::new(false),
            clock,
            &mut |e| out.push(e),
        );
        assert!(
            matches!(out.last(), Some(ControlEvent::Progress(p)) if *p >= 1.0),
            "{out:?}"
        );
        out
    }

    fn run(&self, now: &str) -> Vec<ControlEvent> {
        self.run_with(&at(now), &ControlOptions::default())
    }

    /// Ressources demandées par `method`, sans le MPD.
    fn asked(&self, method: &str) -> Vec<String> {
        self.server
            .requests()
            .into_iter()
            .filter(|(m, p, _)| m == method && p != "/manifest.mpd")
            .map(|(_, p, _)| p)
            .collect()
    }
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

fn with_id<'m>(msgs: &'m [Message], id: &str) -> Vec<&'m Message> {
    msgs.iter().filter(|m| m.id == id).collect()
}

fn faults(msgs: &[Message]) -> Vec<&Message> {
    msgs.iter()
        .filter(|m| m.severity != Severity::Info)
        .collect()
}

fn uint(m: &Message, name: &str) -> Option<u64> {
    m.params.iter().find_map(|(k, v)| match v {
        Param::UInt(n) if *k == name => Some(*n),
        _ => None,
    })
}

fn text<'m>(m: &'m Message, name: &str) -> Option<&'m str> {
    m.params.iter().find_map(|(k, v)| match v {
        Param::Text(t) if *k == name => Some(t.as_str()),
        _ => None,
    })
}

fn found(events: &[ControlEvent], v: u32) -> Option<Arc<Reconstructed>> {
    events.iter().find_map(|e| match e {
        ControlEvent::Reconstructed { variant, result } if *variant == v => {
            Some(Arc::clone(result))
        }
        _ => None,
    })
}

fn names(plans: &[SegmentPlan]) -> Vec<&str> {
    plans
        .iter()
        .map(|p| p.uri.path().rsplit('/').next().unwrap())
        .collect()
}

fn rep(period: u32) -> RepRef {
    RepRef {
        period,
        set: 0,
        rep: 0,
    }
}

/// Variante ouverte et indexée : ses lignes, son nombre d'images et ses messages.
struct Opened {
    rows: Vec<SegmentRow>,
    frames: u32,
    messages: Vec<StoredMessage>,
}

/// Ouvre la variante `n` avec ses segments reconstitués, comme le moteur.
fn opened(env: &Env, n: u32, extra: Option<Arc<Reconstructed>>) -> Opened {
    let ws = Arc::new(Workspace::temporary().unwrap());
    let input = VariantInput {
        resolver: Arc::clone(&env.resolver),
        cache: ws.create_seg_cache().unwrap(),
        cancel: Arc::new(AtomicBool::new(false)),
        workspace: Arc::clone(&ws),
        reconstructed: extra,
        dash_indexes: Some(Arc::clone(&env.indexes)),
    };
    let store = ws.create_store(StoreOptions::default()).unwrap();
    let m: Box<dyn MediaFile> = Registry::mvp_opts(OpenOptions::default())
        .open_variant(&env.manifest(), VariantRef::Variant(n), input, store)
        .unwrap();
    let t0 = Instant::now();
    while m.index_end().is_none() {
        assert!(t0.elapsed() < Duration::from_mins(1), "indexation sans fin");
        std::thread::sleep(Duration::from_millis(5));
    }
    m.index_end().unwrap().unwrap();
    m.store().flush().unwrap();
    let table = Arc::clone(m.ott().unwrap().table.as_ref().unwrap());
    let video = m.videos().first().unwrap().id;
    let out = Opened {
        rows: table.rows(0, table.len()),
        frames: m.source(video).map_or(0, |s| s.len()),
        messages: m
            .store()
            .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
            .unwrap(),
    };
    m.close();
    out
}

// ------------------------------------------------------------------ reconstitution

/// 5 segments avant la fenêtre et 2 après, chacun dans sa Period ; ouverts, ils n'ont ni durée
/// déclarée ni discontinuité, et prennent l'init du segment voisin.
#[covers("DASH.RECON.01", "HLS.RECON.05", "HLS.RECON.07")]
#[test]
fn dynamic_finds_before_and_after() {
    let env = edited("dash_dynamic", &[]);
    let events = env.run("2026-01-01T00:00:20Z");
    let r = found(&events, 0).unwrap();
    assert_eq!(
        names(&r.before),
        [
            "seg-0-1.m4s",
            "seg-0-2.m4s",
            "seg-0-3.m4s",
            "seg-0-4.m4s",
            "seg-0-5.m4s"
        ]
    );
    assert_eq!(names(&r.after), ["seg-0-11.m4s", "seg-0-12.m4s"]);
    assert_eq!(r.len(), 7);
    let all = || r.before.iter().chain(&r.after);
    assert!(all().all(|p| p.origin == SegmentOrigin::Reconstructed));
    assert!(all().all(|p| p.declared_start.is_none() && p.declared_duration.is_none()));
    assert!(all().all(|p| p.key.is_none() && !p.discontinuity));
    // Rang dans la Period : après ceux du MPD (2 dans la Period 1) ; avant, compté depuis 2^32.
    let seqs = |p: &[SegmentPlan]| p.iter().map(|p| p.seq).collect::<Vec<_>>();
    assert_eq!(seqs(&r.after), [(1 << 32) | 2, (1 << 32) | 3]);
    let before: Vec<u64> = (1..=5).rev().map(|k| (1 << 32) - k).collect();
    assert_eq!(seqs(&r.before), before);
    let place = |period, n| {
        Some(DashSeg {
            period,
            number: Some(n),
            time: None,
        })
    };
    assert_eq!(
        (r.before[0].dash, r.after[1].dash),
        (place(0, 1), place(1, 12))
    );
    // Sondage arrêté après 3 absences (par lots de 4) ; aucun numéro deux fois, bien que la variante
    // 3 (même Representation, Period 1) prolonge la même fin.
    let mut asked = env.asked("HEAD");
    asked.retain(|p| p.starts_with("/seg-0-"));
    asked.sort();
    let mut want: Vec<String> = (0..=5)
        .chain(11..=18)
        .map(|n| format!("/seg-0-{n}.m4s"))
        .collect();
    want.sort();
    assert_eq!(asked, want);
    // Une variante de la Period 1 n'a rien avant elle qui ne soit déjà listé.
    let later = found(&events, 3).unwrap();
    assert_eq!(
        (later.before.len(), names(&later.after)),
        (0, names(&r.after))
    );

    let msgs = messages(&events);
    let said = with_id(&msgs, "dash-reconstructed");
    assert_eq!(said.len(), 6, "{msgs:#?}");
    assert_eq!(
        (said[0].severity, said[0].sub_family),
        (Severity::Info, "Live")
    );
    assert_eq!(
        (uint(said[0], "before"), uint(said[0], "after")),
        (Some(5), Some(2))
    );
    assert_eq!(uint(said[0], "variant"), Some(0));
    // Un direct sain n'a aucun défaut, et aucun message HLS.
    assert!(faults(&msgs).is_empty(), "{msgs:#?}");
    assert!(msgs.iter().all(|m| !m.id.starts_with("hls-")));

    let Opened { rows, frames, .. } = opened(&env, 0, Some(r));
    assert_eq!((rows.len(), frames), (12, 600));
    let origins: Vec<bool> = rows
        .iter()
        .map(|r| r.origin == SegmentOrigin::Reconstructed)
        .collect();
    let mut want = [false; 12];
    want[..5].fill(true);
    want[10..].fill(true);
    assert_eq!(origins, want);
}

/// Un défaut de continuité à une limite reconstituée est un avertissement marqué ; le même entre
/// deux segments du MPD reste une erreur.
#[covers("HLS.RECON.06", "DASH.RECON.01")]
#[test]
fn reconstructed_boundary_is_soft() {
    for (shifted, soft) in [(5, true), (7, false)] {
        let mut spec = DashSpec::new("dash_dynamic");
        // Ce segment et les suivants : un seul saut.
        spec.tfdt_shift = (shifted..=12)
            .map(|n| (("0".to_owned(), n), 12_800))
            .collect();
        let env = env_at(DashFixture::build(&spec).dir);
        let r = found(&env.run("2026-01-01T00:00:20Z"), 0);
        assert_eq!(r.as_ref().unwrap().before.len(), 5);
        let msgs = opened(&env, 0, r).messages;
        let marked = |m: &StoredMessage| {
            m.params
                .iter()
                .any(|(k, v)| k == "reconstructed" && *v == Param::Text("true".into()))
        };
        let gaps: Vec<_> = msgs.iter().filter(|m| m.id == "mp4-tfdt-gap").collect();
        assert!(!gaps.is_empty(), "{msgs:#?}");
        for m in gaps {
            let want = if soft {
                (Severity::Warning, true)
            } else {
                (Severity::Error, false)
            };
            assert_eq!((m.severity, marked(m)), want, "{m:?}");
        }
    }
}

#[covers("DASH.RECON.01")]
#[test]
fn reconstruct_disabled() {
    let env = edited("dash_dynamic", &[]);
    let opts = ControlOptions {
        reconstruct_live: false,
        ..ControlOptions::default()
    };
    let events = env.run_with(&at("2026-01-01T00:00:20Z"), &opts);
    assert!(found(&events, 0).is_none());
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ControlEvent::ReconstructionDone))
    );
    let asked = [env.asked("HEAD"), env.asked("GET")].concat();
    // Segments 6 à 10 du MPD et inits, rien d'autre.
    let listed =
        |p: &String| p.starts_with("/init-") || (6..=10).any(|n| p.ends_with(&format!("-{n}.m4s")));
    assert!(!asked.is_empty() && asked.iter().all(listed), "{asked:?}");
}

/// Liste, fichier unique : rien n'est sondé hors du MPD, et c'est dit.
#[covers("DASH.RECON.01")]
#[test]
fn list_and_base_not_reconstructed() {
    for (info, kind) in [
        (
            r#"<SegmentList duration="2"><SegmentURL media="s1.m4s"/><SegmentURL media="s2.m4s"/></SegmentList>"#,
            "SegmentList",
        ),
        (
            r#"<BaseURL>v.mp4</BaseURL><SegmentBase indexRange="0-99"/>"#,
            "SegmentBase",
        ),
        ("<BaseURL>v.mp4</BaseURL>", "BaseURL"),
    ] {
        let env = inline("", &period(r#"start="PT0S" duration="PT4S""#, info));
        let events = env.run("2026-01-01T00:00:04Z");
        let msgs = messages(&events);
        let said = with_id(&msgs, "dash-reconstruct-not-template");
        assert_eq!(said.len(), 1, "{msgs:#?}");
        assert_eq!(
            (said[0].severity, said[0].sub_family),
            (Severity::Info, "Live")
        );
        assert_eq!(text(said[0], "addressing"), Some(kind));
        assert_eq!(uint(said[0], "variant"), Some(0));
        assert!(found(&events, 0).is_none());
        let asked = [env.asked("HEAD"), env.asked("GET")].concat();
        assert!(
            asked
                .iter()
                .all(|p| ["/s1.m4s", "/s2.m4s", "/v.mp4"].contains(&p.as_str())),
            "{asked:?}"
        );
    }
}

#[covers("DASH.RECON.01")]
#[test]
fn time_variable_duration() {
    let s = r#"<S t="1800000" d="180000" r="1"/><S d="90000"/>"#;
    let env = inline(
        "",
        &period(r#"start="PT0S""#, &timeline("s-$Time$.m4s", 1, s)),
    );
    let events = env.run("2026-01-01T00:00:30Z");
    let msgs = messages(&events);
    let said = with_id(&msgs, "dash-reconstruct-variable-duration");
    assert_eq!(said.len(), 1, "{msgs:#?}");
    assert_eq!(
        (said[0].severity, said[0].sub_family),
        (Severity::Info, "Live")
    );
    assert!(found(&events, 0).is_none());
    assert_eq!(env.asked("HEAD").len(), 0);
    // Même message par la fonction publique.
    let m = env.manifest();
    let e = template_pattern(m.dash().unwrap(), rep(0)).unwrap_err();
    assert_eq!(e.id, "dash-reconstruct-variable-duration");
    // En `$Number$`, la durée n'entre pas dans le nom.
    let env = inline(
        "",
        &period(r#"start="PT0S""#, &timeline("s-$Number$.m4s", 9, s)),
    );
    let events = env.run("2026-01-01T00:00:30Z");
    assert!(found(&events, 0).is_some());
}

/// Modèle qui varie par deux valeurs : pas de motif, et c'est dit.
#[covers("DASH.RECON.01")]
#[test]
fn ambiguous_template_is_said() {
    let s = r#"<S t="1800000" d="180000" r="1"/>"#;
    let env = inline(
        "",
        &period(r#"start="PT0S""#, &timeline("$Number$/s-$Time$.m4s", 1, s)),
    );
    let msgs = messages(&env.run("2026-01-01T00:00:30Z"));
    assert_eq!(with_id(&msgs, "dash-reconstruct-no-pattern").len(), 1);
    assert_eq!(env.asked("HEAD").len(), 0);
}

#[covers("DASH.RECON.01")]
#[test]
fn phase1_before_sidx() {
    // Vidéo en modèle, et une autre en `SegmentBase`.
    let body = period(
        r#"start="PT0S""#,
        &timeline("s-$Number$.m4s", 5, r#"<S t="0" d="180000" r="1"/>"#),
    )
    .replace(
        "</AdaptationSet>",
        r#"<Representation id="b" bandwidth="2000"><BaseURL>v.mp4</BaseURL><SegmentBase indexRange="801-912" timescale="12800"><Initialization range="0-800"/></SegmentBase></Representation></AdaptationSet>"#,
    );
    let env = inline("", &body);
    let single = DashFixture::build(&DashSpec::new("dash_single_file"));
    std::fs::copy(
        single.dir.path().join("manifest-stream0.mp4"),
        env.dir.path().join("v.mp4"),
    )
    .unwrap();
    let m = env.manifest();
    let mut events = Vec::new();
    DashControl::run_at(
        &m,
        &ControlOptions::default(),
        &env.indexes,
        &env.resolver,
        &AtomicBool::new(false),
        &at("2026-01-01T00:00:30Z"),
        &mut |e| {
            if matches!(e, ControlEvent::ReconstructionDone) {
                // Aucune lecture : les seules requêtes sont celles de la reconstitution.
                assert_eq!(env.asked("GET").len(), 0);
                let asked = env.asked("HEAD");
                assert!(
                    asked.iter().all(|p| p != "/v.mp4" && p != "/s-5.m4s"),
                    "{asked:?}"
                );
            }
            events.push(e);
        },
    );
    let first = |f: &dyn Fn(&ControlEvent) -> bool| events.iter().position(f).unwrap();
    let recon = first(&|e| matches!(e, ControlEvent::Reconstructed { .. }));
    let done = first(&|e| matches!(e, ControlEvent::ReconstructionDone));
    let indexed = first(&|e| matches!(e, ControlEvent::Indexed { .. }));
    let groups = first(&|e| matches!(e, ControlEvent::AlignmentGroups(_)));
    assert!(recon < done && done < indexed && done < groups);
}

/// `$Time$` : les instants reculent d'une durée, jamais sous zéro ; la largeur du modèle est gardée.
#[covers("DASH.RECON.01")]
#[test]
fn time_pattern_step() {
    let s = r#"<S t="540000" d="180000" r="1"/>"#;
    let info = timeline("d/s-$Time%08d$.m4s?k=a%2Fb", 4, s);
    let env = inline("", &period(r#"start="PT0S""#, &info));
    std::fs::create_dir(env.dir.path().join("d")).unwrap();
    for t in [180_000, 360_000, 900_000] {
        std::fs::write(env.dir.path().join(format!("d/s-{t:08}.m4s")), b"x").unwrap();
    }
    let m = env.manifest();
    let p = template_pattern(m.dash().unwrap(), rep(0)).unwrap();
    let base = env.server.url("/d/s-");
    let want = UriPattern {
        prefix: base.to_string(),
        width: 8,
        suffix: ".m4s?k=a%2Fb".into(),
        offset: 540_000,
        step: 180_000,
    };
    assert_eq!(p, want);
    assert_eq!(
        (p.number(1), p.seq(900_000), p.seq(900_001)),
        (Some(720_000), Some(2), None)
    );
    assert_eq!(p.parse(&p.name(720_000)), Some(720_000));
    assert_eq!(p.parse(&p.name(720_001)), None);

    let r = found(&env.run("2026-01-01T00:00:30Z"), 0).unwrap();
    assert_eq!(names(&r.before), ["s-00180000.m4s", "s-00360000.m4s"]);
    assert_eq!(names(&r.after), ["s-00900000.m4s"]);
    assert_eq!(r.after[0].uri.query(), Some("k=a%2Fb"));
    assert_eq!(r.after[0].dash.unwrap().time, Some(900_000));
    let mut asked = env.asked("HEAD");
    asked.retain(|p| p.starts_with("/d/"));
    let of = |t: u64| {
        asked
            .iter()
            .filter(|p| p.contains(&format!("{t:08}")))
            .count()
    };
    assert_eq!((of(360_000), of(180_000), of(0)), (1, 1, 1), "{asked:?}");
}

/// Valeurs extrêmes d'une timeline : ni panique, ni boucle, ni instant sous zéro.
#[covers("DASH.RECON.01")]
#[test]
fn extreme_timelines_are_harmless() {
    let max = u64::MAX;
    for (media, start, s) in [
        ("s-$Time$.m4s", 1, format!(r#"<S t="{max}" d="{max}"/>"#)),
        ("s-$Time%032d$.m4s", 1, format!(r#"<S t="1" d="{max}"/>"#)),
        ("s-$Number$.m4s", max, r#"<S t="0" d="1"/>"#.to_owned()),
        (
            "s-$Number%020d$.m4s",
            max - 1,
            r#"<S t="0" d="1" r="5"/>"#.to_owned(),
        ),
        (
            "s-$Number$.m4s",
            0,
            format!(r#"<S t="{max}" d="1" r="9"/>"#),
        ),
    ] {
        let body = period(r#"start="PT0S""#, &timeline(media, start, &s));
        inline("", &body).run("9999-12-31T23:59:59Z");
        let env = inline(r#"timeShiftBufferDepth="PT18446744073S""#, &body);
        judged(&env, "0001-01-01T00:00:00Z", "9999-12-31T23:59:59Z");
        assert!(env.asked("HEAD").len() < 40);
    }
}

/// Un MPD distant dont le modèle désigne un fichier local : aucun fichier n'est sondé.
#[covers("DASH.RECON.01")]
#[test]
fn remote_mpd_never_probes_a_file() {
    struct NoFiles(Arc<AtomicBool>);
    impl Resolver for NoFiles {
        fn open(&self, _: &Location) -> Result<Source, IoError> {
            self.0.store(true, Ordering::SeqCst);
            Err(IoError::InvalidData("test"))
        }
    }
    let info = timeline(
        "file:///home/demo/s-$Number$.m4s",
        5,
        r#"<S t="0" d="1" r="1"/>"#,
    );
    let mut env = inline("", &period(r#"start="PT0S""#, &info));
    let touched = Arc::new(AtomicBool::new(false));
    env.resolver = Arc::new(NetResolver::remote(
        Arc::new(HttpClient::new(HttpConfig::default()).unwrap()),
        Arc::new(AtomicBool::new(false)),
        Arc::new(NoFiles(Arc::clone(&touched))),
    ));
    let events = env.run("2026-01-01T00:00:30Z");
    assert!(!touched.load(Ordering::SeqCst));
    assert!(found(&events, 0).is_none_or(|r| r.is_empty()));
}

/// Un motif n'est jamais une adresse refusée, même sans segment à lui comparer (`@duration`, Period
/// sans fin).
#[covers("DASH.RECON.01")]
#[test]
fn a_refused_address_makes_no_pattern() {
    let of = |media: &str| {
        let info = format!(r#"<SegmentTemplate duration="2" media="{media}"/>"#);
        let env = inline("", &period(r#"start="PT0S""#, &info));
        let m = env.manifest();
        template_pattern(m.dash().unwrap(), rep(0)).map_err(|m| m.id)
    };
    assert!(of("s-$Number$.m4s").is_ok());
    assert_eq!(
        of("file:///home/demo/s-$Number$.m4s"),
        Err("dash-reconstruct-no-pattern")
    );
}

#[covers("DASH.RECON.01", "DASH.CHECK.12")]
#[test]
fn at_most_four_probes_at_once() {
    let env = edited("dash_dynamic", &[]);
    env.server
        .fault("*", Fault::Latency(Duration::from_millis(20)));
    env.run("2026-01-01T00:00:20Z");
    assert_eq!(env.server.max_in_flight(), NET_CONNECTIONS);
}

/// Serveur figé pendant le sondage : le contrôle s'arrête en moins de 500 ms, sans finir la phase 1.
#[covers("DASH.RECON.01", "PERF.JOB.01")]
#[test]
fn cancel_stops_the_probes() {
    let env = edited("dash_dynamic", &[]);
    let m = env.manifest();
    env.server.fault("*", Fault::Stall);
    let cancel = AtomicBool::new(false);
    let mut events = Vec::new();
    let waited = std::thread::scope(|s| {
        let stop = s.spawn(|| {
            let t0 = Instant::now();
            while env.asked("HEAD").is_empty() {
                assert!(t0.elapsed() < Duration::from_secs(20), "aucun sondage");
                std::thread::sleep(Duration::from_millis(2));
            }
            cancel.store(true, Ordering::SeqCst);
            Instant::now()
        });
        DashControl::run_at(
            &m,
            &ControlOptions::default(),
            &env.indexes,
            &env.resolver,
            &cancel,
            &at("2026-01-01T00:00:20Z"),
            &mut |e| events.push(e),
        );
        let end = Instant::now();
        end.saturating_duration_since(stop.join().unwrap())
    });
    assert!(waited < Duration::from_millis(500), "{waited:?}");
    assert!(!events.iter().any(|e| matches!(
        e,
        ControlEvent::ReconstructionDone | ControlEvent::Reconstructed { .. }
    )));
}

// ------------------------------------------------------------------ fenêtre

/// Fenêtre calculée une fois par contrôle, citée avec son heure ; elle seule est contrôlée, le
/// reste est reconstitué.
#[covers("DASH.LIVE.01", "DASH.RECON.01")]
#[test]
fn window_from_clock() {
    let info = r#"<SegmentTemplate timescale="1000" duration="2000" startNumber="1" media="s-$Number$.m4s"/>"#;
    let env = inline(
        r#"timeShiftBufferDepth="PT30S""#,
        &period(r#"start="PT0S""#, info),
    );
    let m = env.manifest();
    let now = parse_datetime("2026-01-01T00:01:40Z").unwrap();
    assert_eq!(live_window(m.dash().unwrap(), rep(0), now), Some(36..51));
    let clock = at("2026-01-01T00:01:40Z");
    let msgs = messages(&env.run_with(&clock, &ControlOptions::default()));
    // Une lecture pour la fenêtre, une pour juger ses segments, tous absents ici.
    assert_eq!(*clock.1.lock().unwrap(), 2);
    let w = with_id(&msgs, "dash-live-window");
    assert_eq!(w.len(), 1, "{msgs:#?}");
    assert_eq!((w[0].severity, w[0].sub_family), (Severity::Info, "Live"));
    assert_eq!(text(w[0], "now"), Some("2026-01-01T00:01:40Z"));
    assert_eq!(
        (uint(w[0], "first"), uint(w[0], "last")),
        (Some(36), Some(50))
    );

    // Segments 3 et 4 dans la fenêtre à 8 s ; 1, 2, 5 et 6 gardés par le serveur.
    let env = live_number(&[]);
    let events = env.run("2026-01-01T00:00:08.7Z");
    let msgs = messages(&events);
    assert!(faults(&msgs).is_empty(), "{msgs:#?}");
    for n in 1..=6 {
        // Lus par leur tête : ceux de la fenêtre seulement.
        let reads = env
            .asked("GET")
            .iter()
            .filter(|p| **p == format!("/seg-0-{n}.m4s"))
            .count();
        assert_eq!(reads, usize::from((3..=4).contains(&n)), "segment {n}");
    }
    let r = found(&events, 0).unwrap();
    assert_eq!(names(&r.before), ["seg-0-1.m4s", "seg-0-2.m4s"]);
    assert_eq!(names(&r.after), ["seg-0-5.m4s", "seg-0-6.m4s"]);
    // Aucun numéro sous `@startNumber`.
    assert!(!env.asked("HEAD").contains(&"/seg-0-0.m4s".to_owned()));
    // La Representation ouverte ensuite a la même fenêtre.
    let Opened { rows, frames, .. } = opened(&env, 0, Some(r));
    assert_eq!((rows.len(), frames), (6, 300));
    let numbers: Vec<_> = rows.iter().map(|r| r.dash.unwrap().number).collect();
    assert_eq!(numbers, (1..=6).map(Some).collect::<Vec<_>>());
}

/// `SegmentTimeline` dont le dernier `S` se répète sans fin (`r="-1"`), Period sans durée : les
/// segments sont ceux de la fenêtre à l'heure du contrôle, pas le seul 1er de la diffusion.
#[covers("DASH.LIVE.01", "DASH.SEG.02")]
#[test]
fn window_of_an_open_timeline() {
    let info = timeline("s-$Number$.m4s", 1, r#"<S t="0" d="180000" r="-1"/>"#);
    let env = inline(
        r#"timeShiftBufferDepth="PT60S""#,
        &period(r#"start="PT0S""#, &info),
    );
    let m = env.manifest();
    let now = parse_datetime("2026-01-01T01:00:00Z").unwrap();
    assert_eq!(
        live_window(m.dash().unwrap(), rep(0), now),
        Some(1771..1801)
    );
    let events = env.run("2026-01-01T01:00:00Z");
    let msgs = messages(&events);
    let w = with_id(&msgs, "dash-live-window");
    assert_eq!(w.len(), 1, "{msgs:#?}");
    assert_eq!(
        (uint(w[0], "first"), uint(w[0], "last")),
        (Some(1771), Some(1800))
    );
    // Le 1er segment de la diffusion a quitté le serveur : jamais demandé.
    let asked = [env.asked("HEAD"), env.asked("GET")].concat();
    assert!(!asked.contains(&"/s-1.m4s".to_owned()), "{asked:?}");
    assert!(asked.contains(&"/s-1800.m4s".to_owned()), "{asked:?}");

    // Sans `availabilityStartTime`, la suite ouverte ne se calcule pas : dit.
    let path = env.dir.path().join("manifest.mpd");
    let mpd = std::fs::read_to_string(&path).unwrap();
    let mpd = mpd.replace(r#"availabilityStartTime="2026-01-01T00:00:00Z""#, "");
    std::fs::write(path, mpd).unwrap();
    let msgs = messages(&env.run("2026-01-01T01:00:00Z"));
    let said = with_id(&msgs, "dash-live-window-empty");
    assert_eq!((said.len(), text(said[0], "reason")), (1, Some("undated")));
}

/// Direct de 21 100 Representations sans segment disponible : un message chacune, sans requête.
fn crowded() -> Env {
    use std::fmt::Write as _;
    let mut body = r#"<Period start="PT0S"><SegmentTemplate media="$RepresentationID$-$Number$.m4s" duration="2"/><AdaptationSet contentType="video" mimeType="video/mp4">"#.to_owned();
    for k in 0..21_100 {
        write!(body, r#"<Representation id="{k}" bandwidth="1"/>"#).unwrap();
    }
    body += "</AdaptationSet></Period>";
    inline("", &body)
}

/// Les messages de fin sont bornés eux aussi : 1 000 Representations nommées, puis un seul décompte
/// sur la racine pour les autres.
#[covers("DASH.CHECK.05", "DASH.CHECK.12")]
#[test]
fn closing_messages_are_bounded() {
    let env = crowded();
    let msgs = messages(&env.run("2025-12-31T23:00:00Z"));
    assert_eq!(with_id(&msgs, "dash-live-window-empty").len(), 20_000);
    let capped = with_id(&msgs, "dash-findings-capped");
    assert_eq!(capped.len(), 1_001);
    let (rest, named) = capped.split_last().unwrap();
    assert!(named.iter().all(|m| uint(m, "omitted") == Some(1)));
    assert!(
        (20_000..)
            .zip(named)
            .all(|(n, m)| uint(m, "variant") == Some(n))
    );
    assert_eq!(uint(rest, "omitted"), Some(100));
    assert_eq!(text(rest, "message"), Some("dash-live-window-empty"));
    assert_eq!(
        (uint(rest, "variant"), text(rest, "path")),
        (None, Some("MPD"))
    );
    assert_eq!(rest.severity, Severity::Info);
}

/// Annulation pendant les messages de fin : le reste tient en un décompte.
#[covers("DASH.CHECK.12")]
#[test]
fn cancel_shortens_the_closing_messages() {
    let env = crowded();
    let m = env.manifest();
    let cancel = AtomicBool::new(false);
    let mut capped = Vec::new();
    DashControl::run_at(
        &m,
        &ControlOptions::default(),
        &env.indexes,
        &env.resolver,
        &cancel,
        &at("2025-12-31T23:00:00Z"),
        &mut |e| {
            if let ControlEvent::Message(m) = e
                && m.id == "dash-findings-capped"
            {
                cancel.store(true, Ordering::SeqCst);
                capped.push(m);
            }
        },
    );
    let omitted: Vec<_> = capped.iter().map(|m| uint(m, "omitted").unwrap()).collect();
    assert_eq!(omitted, [1, 1_099]);
}

/// Dernier segment d'un direct créé et pas encore écrit (200, 0 octet) : pas encore publié. Un
/// segment vide plus tôt est un défaut.
#[covers("DASH.LIVE.01", "DASH.CHECK.05")]
#[test]
fn an_empty_last_segment_is_not_published_yet() {
    let deep = [(
        r#"timeShiftBufferDepth="PT4S""#,
        r#"timeShiftBufferDepth="PT12S""#,
    )];
    let run = |n: u32| {
        let env = live_number(&deep);
        std::fs::write(env.dir.path().join(format!("seg-0-{n}.m4s")), []).unwrap();
        // Fenêtre 1 à 6.
        messages(&env.run("2026-01-01T00:00:12Z"))
    };
    let msgs = run(6);
    assert!(faults(&msgs).is_empty(), "{msgs:#?}");
    let edges = with_id(&msgs, "dash-live-edge-missing");
    assert_eq!(edges.len(), 1);
    assert_eq!(
        (uint(edges[0], "after"), uint(edges[0], "after_number")),
        (Some(1), Some(6))
    );
    // Au bord, mais suivi d'un segment entier ; puis loin du bord.
    for n in [5, 3] {
        let msgs = run(n);
        let found = faults(&msgs);
        assert_eq!(found.len(), 1, "{msgs:#?}");
        assert_eq!(found[0].id, "dash-segment-empty");
        assert_eq!(uint(found[0], "segment"), Some(u64::from(n)));
    }
}

/// Horloge en retard sur `availabilityStartTime` : fenêtre vide, dite, et rien n'est demandé hors
/// des inits.
#[covers("DASH.LIVE.01")]
#[test]
fn late_clock_gives_an_empty_window() {
    let env = live_number(&[]);
    let events = env.run("2025-12-31T23:00:00Z");
    let msgs = messages(&events);
    let said = with_id(&msgs, "dash-live-window-empty");
    assert_eq!(said.len(), 3, "{msgs:#?}");
    assert_eq!(text(said[0], "now"), Some("2025-12-31T23:00:00Z"));
    assert!(faults(&msgs).is_empty(), "{msgs:#?}");
    let asked = [env.asked("HEAD"), env.asked("GET")].concat();
    assert!(asked.iter().all(|p| p.starts_with("/init-")), "{asked:?}");
    // Sans `availabilityStartTime`, la fenêtre ne se calcule pas : dit aussi.
    let env = live_number(&[(r#"availabilityStartTime="2026-01-01T00:00:00Z""#, "")]);
    let msgs = messages(&env.run("2026-01-01T00:00:08Z"));
    let said = with_id(&msgs, "dash-live-window-empty");
    assert_eq!((said.len(), text(said[0], "reason")), (3, Some("undated")));
}

/// Horloge en avance : les segments pas encore publiés ne sont pas des défauts ; un trou au milieu
/// de la fenêtre en est un.
#[covers("DASH.LIVE.01", "DASH.CHECK.05")]
#[test]
fn absent_window_edges_are_not_faults() {
    let deep = [(
        r#"timeShiftBufferDepth="PT4S""#,
        r#"timeShiftBufferDepth="PT14S""#,
    )];
    let env = live_number(&deep);
    // Fenêtre 2 à 8, le serveur a 3 à 6 sauf 4.
    for rep in 0..3 {
        for n in [2, 4] {
            std::fs::remove_file(env.dir.path().join(format!("seg-{rep}-{n}.m4s"))).unwrap();
        }
    }
    let msgs = messages(&env.run("2026-01-01T00:00:16Z"));
    let mut edges = with_id(&msgs, "dash-live-edge-missing");
    assert_eq!(edges.len(), 3, "{msgs:#?}");
    // Les Representations finissent dans un ordre quelconque.
    edges.sort_by_key(|m| text(m, "before_uri"));
    for (rep, m) in edges.iter().enumerate() {
        assert_eq!((m.severity, m.sub_family), (Severity::Info, "Live"));
        assert_eq!((uint(m, "before"), uint(m, "after")), (Some(1), Some(2)));
        // Chaque bord cite son premier segment absent.
        let uri = |n: u32| env.server.url(&format!("/seg-{rep}-{n}.m4s")).to_string();
        assert_eq!(uint(m, "before_number"), Some(2));
        assert_eq!(text(m, "before_uri"), Some(uri(2).as_str()));
        assert_eq!(uint(m, "after_number"), Some(7));
        assert_eq!(text(m, "after_uri"), Some(uri(7).as_str()));
    }
    let lost = with_id(&msgs, "dash-segment-unreachable");
    assert_eq!(lost.len(), 3);
    assert!(lost.iter().all(|m| uint(m, "segment") == Some(4)));
    assert_eq!(faults(&msgs).len(), 3, "{msgs:#?}");

    // Une autre erreur que l'absence reste un défaut, au bord aussi.
    let env = live_number(&[]);
    env.server.fault("/seg-0-4.m4s", Fault::Status(500));
    let msgs = messages(&env.run("2026-01-01T00:00:08Z"));
    assert_eq!(with_id(&msgs, "dash-segment-unreachable").len(), 1);
}

/// Rien de la fenêtre n'est là (2 segments, pourtant sous la marge) : des défauts.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_wholly_absent_window_is_a_fault() {
    let env = live_number(&[]);
    let msgs = messages(&env.run("2026-01-01T01:00:00Z"));
    assert_eq!(with_id(&msgs, "dash-live-edge-missing").len(), 0);
    assert_eq!(with_id(&msgs, "dash-segment-unreachable").len(), 6);
}

/// Fin de fenêtre : 3 absents, plus que la marge d'horloge, sont tous des défauts.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_stopped_broadcast_is_a_fault() {
    let deep = [(
        r#"timeShiftBufferDepth="PT4S""#,
        r#"timeShiftBufferDepth="PT10S""#,
    )];
    let env = live_number(&deep);
    let msgs = messages(&env.run("2026-01-01T00:00:18Z"));
    assert_eq!(with_id(&msgs, "dash-live-edge-missing").len(), 0);
    assert_eq!(lost_numbers(&msgs, 0), [7, 8, 9]);
}

/// Numéros des segments injoignables de la variante `v`.
fn lost_numbers(msgs: &[Message], v: u64) -> Vec<u64> {
    with_id(msgs, "dash-segment-unreachable")
        .iter()
        .filter(|m| uint(m, "variant") == Some(v))
        .filter_map(|m| uint(m, "segment"))
        .collect()
}

/// Direct d'une timeline de `count` segments de 2 s (numéros 1 à `count`), les `gone` premiers
/// absents du serveur ; `timeShiftBufferDepth` de la durée de tous.
fn listed(count: u64, gone: u64) -> Env {
    let depth = format!(r#"timeShiftBufferDepth="PT{}S""#, 2 * count);
    listed_with(&depth, count, gone)
}

/// [`listed`], attributs `attrs` du MPD.
fn listed_with(attrs: &str, count: u64, gone: u64) -> Env {
    let s = format!(r#"<S t="0" d="180000" r="{}"/>"#, count - 1);
    let info = timeline("s-$Number$.m4s", 1, &s);
    let env = inline(attrs, &period(r#"start="PT0S""#, &info));
    for n in gone + 1..=count {
        std::fs::write(env.dir.path().join(format!("s-{n}.m4s")), b"x").unwrap();
    }
    env
}

/// Un serveur qui a perdu presque toute la fenêtre n'est pas sain : chaque segment est cité.
#[covers("DASH.CHECK.05")]
#[test]
fn a_mostly_lost_window_is_a_fault() {
    let msgs = messages(&listed(50, 49).run("2026-01-01T00:01:40Z"));
    assert_eq!(with_id(&msgs, "dash-live-edge-missing").len(), 0);
    assert_eq!(lost_numbers(&msgs, 0), (1..=49).collect::<Vec<_>>());
    let lost = with_id(&msgs, "dash-segment-unreachable");
    assert!(lost.iter().all(|m| text(m, "uri").is_some()));
}

/// Au début, la tolérance suit le temps écoulé depuis l'heure de la fenêtre : 5 s, 3 segments de
/// 2 s et 2 de marge.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn expired_segments_follow_the_elapsed_time() {
    for (then, gone, faulty) in [
        ("2026-01-01T00:00:45Z", 5, false),
        ("2026-01-01T00:00:45Z", 6, true),
        ("2026-01-01T00:00:40Z", 2, false),
        ("2026-01-01T00:00:40Z", 3, true),
        // Horloge qui recule : comme si aucun temps n'avait passé.
        ("2026-01-01T00:00:10Z", 2, false),
        ("2026-01-01T00:00:10Z", 3, true),
    ] {
        let env = listed(20, gone);
        let clock = Moved(
            parse_datetime("2026-01-01T00:00:40Z").unwrap(),
            parse_datetime(then).unwrap(),
            AtomicBool::new(false),
        );
        let msgs = messages(&env.run_with(&clock, &ControlOptions::default()));
        let edges = with_id(&msgs, "dash-live-edge-missing");
        let what = format!("{then} {gone} {msgs:#?}");
        if faulty {
            assert_eq!(edges.len(), 0, "{what}");
            assert_eq!(lost_numbers(&msgs, 0), (1..=gone).collect::<Vec<_>>());
        } else {
            assert_eq!(edges.len(), 1, "{what}");
            assert_eq!(uint(edges[0], "before"), Some(gone));
            assert_eq!(lost_numbers(&msgs, 0).len(), 0, "{what}");
        }
    }
}

/// Contrôle de `env`, dont la fenêtre est à `now` et le jugement à `then`.
fn judged(env: &Env, now: &str, then: &str) -> Vec<Message> {
    let clock = Moved(
        parse_datetime(now).unwrap(),
        parse_datetime(then).unwrap(),
        AtomicBool::new(false),
    );
    messages(&env.run_with(&clock, &ControlOptions::default()))
}

/// Seul constat attendu : une information, `before` et `after` segments absents aux bords.
fn assert_edges(msgs: &[Message], before: u64, after: u64) {
    let edges = with_id(msgs, "dash-live-edge-missing");
    assert_eq!(edges.len(), 1, "{msgs:#?}");
    assert_eq!(edges[0].severity, Severity::Info);
    let got = (uint(edges[0], "before"), uint(edges[0], "after"));
    assert_eq!(got, (Some(before), Some(after)));
    assert_eq!(with_id(msgs, "dash-segment-unreachable").len(), 0);
}

/// Fenêtre entière expirée pendant le contrôle (3 segments de 2 s, profondeur de 6 s) : à 12 s, le
/// dernier a pu partir.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_window_expired_during_the_control_is_not_a_fault() {
    let msgs = judged(
        &listed(3, 3),
        "2026-01-01T00:00:06Z",
        "2026-01-01T00:00:12Z",
    );
    assert_edges(&msgs, 3, 0);
}

/// Même fenêtre, juste avant : le dernier segment est encore dû, donc aucun n'est excusé.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_wholly_absent_window_has_no_margin() {
    let msgs = judged(
        &listed(3, 3),
        "2026-01-01T00:00:06Z",
        "2026-01-01T00:00:11.999Z",
    );
    assert_eq!(with_id(&msgs, "dash-live-edge-missing").len(), 0);
    assert_eq!(lost_numbers(&msgs, 0), [1, 2, 3]);
}

/// Même fenêtre, aucun temps écoulé.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_window_absent_at_once_is_a_fault() {
    let msgs = judged(
        &listed(3, 3),
        "2026-01-01T00:00:06Z",
        "2026-01-01T00:00:06Z",
    );
    assert_eq!(with_id(&msgs, "dash-live-edge-missing").len(), 0);
    assert_eq!(lost_numbers(&msgs, 0), [1, 2, 3]);
}

/// Durées 10, 1, 1… et 5 s écoulées : le 1er segment, presque expiré à l'heure de la fenêtre, puis
/// 5 autres, et la marge de 2.
fn uneven(gone: u64) -> Vec<Message> {
    let s = r#"<S t="0" d="900000"/><S d="90000" r="18"/>"#;
    let info = timeline("s-$Number$.m4s", 1, s);
    let env = inline(
        r#"timeShiftBufferDepth="PT28S""#,
        &period(r#"start="PT0S""#, &info),
    );
    for n in gone + 1..=20 {
        std::fs::write(env.dir.path().join(format!("s-{n}.m4s")), b"x").unwrap();
    }
    judged(&env, "2026-01-01T00:00:29Z", "2026-01-01T00:00:34Z")
}

#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_long_first_segment_does_not_hide_the_next_ones() {
    assert_edges(&uneven(8), 8, 0);
}

#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn uneven_durations_stay_bounded() {
    let msgs = uneven(9);
    assert_eq!(with_id(&msgs, "dash-live-edge-missing").len(), 0);
    assert_eq!(lost_numbers(&msgs, 0), (1..=9).collect::<Vec<_>>());
}

/// Direct à `@duration` de 2 s, `timeShiftBufferDepth` de `depth`, dont le serveur n'a aucun segment.
fn silent(depth: &str) -> Env {
    let info = r#"<SegmentTemplate timescale="1" duration="2" media="s-$Number$.m4s"/>"#;
    inline(
        &format!(r#"timeShiftBufferDepth="{depth}""#),
        &period(r#"start="PT0S""#, info),
    )
}

/// Period qui commence : son 1er segment peut n'être pas encore publié.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_starting_period_may_not_be_published_yet() {
    let msgs = messages(&silent("PT30S").run("2026-01-01T00:00:02Z"));
    assert_edges(&msgs, 0, 1);
    let edge = with_id(&msgs, "dash-live-edge-missing")[0];
    assert_eq!(uint(edge, "after_number"), Some(1));
}

/// Au-delà de 2 segments, une Period n'en est plus à son début.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_started_period_is_published() {
    let msgs = messages(&silent("PT30S").run("2026-01-01T00:00:06Z"));
    assert_eq!(with_id(&msgs, "dash-live-edge-missing").len(), 0);
    assert_eq!(lost_numbers(&msgs, 0), [1, 2, 3]);
}

/// Fenêtre d'un segment par sa profondeur, loin du début de la Period : un défaut, même un peu de
/// temps après, comme avec une vraie horloge.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_shallow_window_is_not_a_starting_period() {
    let msgs = judged(
        &silent("PT2S"),
        "2026-01-01T00:00:20Z",
        "2026-01-01T00:00:20.005Z",
    );
    assert_eq!(with_id(&msgs, "dash-live-edge-missing").len(), 0);
    assert_eq!(lost_numbers(&msgs, 0), [10]);
}

/// Même fenêtre, sa profondeur passée : le segment 10, fini à 20 s, a pu partir à 22 s.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_shallow_window_expires_after_its_depth() {
    let msgs = judged(
        &silent("PT2S"),
        "2026-01-01T00:00:20Z",
        "2026-01-01T00:00:22Z",
    );
    assert_edges(&msgs, 1, 0);
}

/// Sans `timeShiftBufferDepth`, rien ne part : une fenêtre absente reste un défaut longtemps après.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_window_without_depth_never_expires() {
    let msgs = judged(
        &listed_with("", 3, 3),
        "2026-01-01T00:00:06Z",
        "2026-01-01T01:00:00Z",
    );
    assert_eq!(with_id(&msgs, "dash-live-edge-missing").len(), 0);
    assert_eq!(lost_numbers(&msgs, 0), [1, 2, 3]);
}

/// De même au début d'une fenêtre dont il reste des segments : la marge de 2, pas plus.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn the_start_without_depth_has_only_the_margin() {
    let msgs = judged(
        &listed_with("", 20, 3),
        "2026-01-01T00:00:40Z",
        "2026-01-01T01:00:00Z",
    );
    assert_eq!(with_id(&msgs, "dash-live-edge-missing").len(), 0);
    assert_eq!(lost_numbers(&msgs, 0), [1, 2, 3]);
}

/// Period qui commence, contrôlée un peu plus tard : son segment est au bord de fin, pas expiré.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn a_starting_period_is_judged_first() {
    let msgs = judged(
        &silent("PT30S"),
        "2026-01-01T00:00:02Z",
        "2026-01-01T00:00:05Z",
    );
    assert_edges(&msgs, 0, 1);
}

/// Period finie à 11 s, profondeur de 4 s : ses segments 5 et 6 (celui-ci coupé à la fin de la
/// Period) ont pu partir à 15 s, pendant le contrôle.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn the_end_of_a_finished_period_expires() {
    let info = r#"<SegmentTemplate timescale="1" duration="2" media="s-$Number$.m4s"/>"#;
    let env = inline(
        r#"timeShiftBufferDepth="PT4S""#,
        &period(r#"start="PT0S" duration="PT11S""#, info),
    );
    let msgs = judged(&env, "2026-01-01T00:00:13.1Z", "2026-01-01T00:00:15Z");
    assert_edges(&msgs, 2, 0);
}

/// Period finie : ses derniers segments sont publiés, leur absence est un défaut.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn the_end_of_a_finished_period_is_published() {
    let env = live_number(&[
        (r#"start="PT0.0S""#, r#"start="PT0.0S" duration="PT12S""#),
        (
            r#"timeShiftBufferDepth="PT4S""#,
            r#"timeShiftBufferDepth="PT12S""#,
        ),
    ]);
    std::fs::remove_file(env.dir.path().join("seg-0-6.m4s")).unwrap();
    // À 12 s, la Period vient de finir.
    let msgs = messages(&env.run("2026-01-01T00:00:12Z"));
    assert_eq!(with_id(&msgs, "dash-live-edge-missing").len(), 0);
    assert_eq!(lost_numbers(&msgs, 0), [6]);
}

/// Segments d'une timeline : le début a pu expirer depuis la lecture du MPD, pas la fin.
#[covers("DASH.CHECK.05", "DASH.LIVE.01")]
#[test]
fn only_the_oldest_listed_segments_may_expire() {
    let mut spec = DashSpec::new("dash_dynamic");
    spec.removed = vec![("0".to_owned(), 6), ("0".to_owned(), 8)];
    spec.edits = vec![MpdEdit::Replace {
        from: "PT10.0S".into(),
        to: "PT8.0S".into(),
    }];
    let env = env_at(DashFixture::build(&spec).dir);
    let msgs = messages(&env.run("2026-01-01T00:00:20Z"));
    let edges = with_id(&msgs, "dash-live-edge-missing");
    assert_eq!(edges.len(), 1, "{msgs:#?}");
    assert_eq!(
        (uint(edges[0], "before"), uint(edges[0], "after")),
        (Some(1), Some(0))
    );
    let lost = with_id(&msgs, "dash-segment-unreachable");
    assert_eq!(lost.len(), 1);
    assert_eq!(uint(lost[0], "segment"), Some(8));
}

/// Period finie de durée connue : les segments de la fenêtre seuls ne font pas une durée fausse, et
/// rien n'est cherché au-delà de sa fin.
#[covers("DASH.LIVE.01", "DASH.RECON.01")]
#[test]
fn finished_period_is_not_judged_by_its_window() {
    let env = live_number(&[(r#"start="PT0.0S""#, r#"start="PT0.0S" duration="PT12S""#)]);
    // À 14 s : les segments 6 seulement sont dans la fenêtre de 4 s.
    let events = env.run("2026-01-01T00:00:14Z");
    let msgs = messages(&events);
    assert!(faults(&msgs).is_empty(), "{msgs:#?}");
    let r = found(&events, 0).unwrap();
    assert_eq!((r.before.len(), r.after.len()), (5, 0));
    assert!(!env.asked("HEAD").contains(&"/seg-0-7.m4s".to_owned()));
}
