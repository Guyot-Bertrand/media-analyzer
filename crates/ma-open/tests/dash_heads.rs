//! Lectures de tête du contrôle de fond d'un MPD (`ma_open::ott::DashControl`, spec M8 §3.3) contre
//! le serveur de test local : alignement, point d'accès, déclaré contre mesuré, protection, inits
//! d'un `AdaptationSet`. Aucune requête ne sort de la machine.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_core::{Message, Param, Severity};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{
    ControlEvent, ControlOptions, DashControl, DashIndexes, NetResolver, OttManifest,
    open_dash_manifest,
};
use ma_open::{FsResolver, Location, Resolver};
use ma_testkit::bmff::{drop_first_sample, push_media, shift_tfdt};
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::hls::segment_from_picture;
use ma_testkit::http::{Fault, TestServer};
use ma_trace::covers;

struct Env {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    server: TestServer,
    dir: tempfile::TempDir,
    resolver: Arc<dyn Resolver>,
}

/// Fixture de `name`, textes `edits` du MPD remplacés (1re occurrence).
fn env(name: &str, edits: &[(&str, &str)]) -> Env {
    let mut spec = DashSpec::new(name);
    spec.edits = edits
        .iter()
        .map(|(from, to)| MpdEdit::Replace {
            from: (*from).to_owned(),
            to: (*to).to_owned(),
        })
        .collect();
    let dir = DashFixture::build(&spec).dir;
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
    }
}

impl Env {
    /// Réécrit le fichier `name` de la fixture.
    fn patch(&self, name: &str, f: impl FnOnce(&mut Vec<u8>)) {
        let path = self.dir.path().join(name);
        let mut b = std::fs::read(&path).unwrap();
        f(&mut b);
        std::fs::write(path, b).unwrap();
    }

    fn manifest(&self) -> Arc<OttManifest> {
        open_dash_manifest(
            &Location::Url(self.server.url("/manifest.mpd")),
            &self.resolver,
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    fn events_with(
        &self,
        opts: &ControlOptions,
        seen: &dyn Fn(&ControlEvent),
    ) -> Vec<ControlEvent> {
        let mut out = Vec::new();
        DashControl::run(
            &self.manifest(),
            opts,
            &DashIndexes::default(),
            &self.resolver,
            &AtomicBool::new(false),
            &mut |e| {
                seen(&e);
                out.push(e);
            },
        );
        assert!(
            matches!(out.last(), Some(ControlEvent::Progress(p)) if *p >= 1.0),
            "{out:?}"
        );
        out
    }

    fn events(&self) -> Vec<ControlEvent> {
        self.events_with(&ControlOptions::default(), &|_| ())
    }

    /// Messages du contrôle au-delà de l'information.
    fn faults(&self) -> Vec<Message> {
        faults(&self.events())
    }

    fn count(&self, method: &str, path: &str) -> usize {
        self.server
            .requests()
            .iter()
            .filter(|(m, p, _)| m == method && p == path)
            .count()
    }
}

fn faults(events: &[ControlEvent]) -> Vec<Message> {
    events
        .iter()
        .filter_map(|e| match e {
            ControlEvent::Message(m) if m.severity != Severity::Info => Some(m.clone()),
            _ => None,
        })
        .collect()
}

fn uint(m: &Message, name: &str) -> Option<u64> {
    m.params.iter().find_map(|(k, v)| match v {
        Param::UInt(n) if *k == name => Some(*n),
        _ => None,
    })
}

fn text<'m>(m: &'m Message, name: &str) -> &'m str {
    m.params
        .iter()
        .find_map(|(k, v)| match v {
            Param::Text(t) if *k == name => Some(t.as_str()),
            _ => None,
        })
        .unwrap_or_default()
}

fn ids(msgs: &[Message]) -> Vec<&str> {
    msgs.iter().map(|m| m.id).collect()
}

/// L'unique message de `msgs`, d'identifiant `id`, de gravité et de sous-famille données.
fn only<'m>(msgs: &'m [Message], id: &str, severity: Severity, sub: &str) -> &'m Message {
    assert_eq!(ids(msgs), [id], "{msgs:#?}");
    assert_eq!((msgs[0].severity, msgs[0].sub_family), (severity, sub));
    &msgs[0]
}

const TEMPLATE: &str = "dash_template_number";
/// 200 ms, dans le timescale des pistes vidéo du corpus.
const SHIFT: i64 = 2_560;

// ------------------------------------------------------------------ alignement

#[covers("DASH.CHECK.06")]
#[test]
fn misaligned_against_base() {
    let check = |m: &Message| {
        assert_eq!((uint(m, "segment"), uint(m, "variant")), (Some(3), Some(1)));
        assert_eq!((uint(m, "base"), uint(m, "count")), (Some(0), Some(1)));
        assert_eq!(
            (text(m, "offset_ms"), text(m, "declared")),
            ("200.0", "false")
        );
    };
    let env1 = env(TEMPLATE, &[]);
    env1.patch("seg-1-3.m4s", |b| shift_tfdt(b, 0, SHIFT));
    let events = env1.events();
    check(only(
        &faults(&events),
        "dash-segment-misaligned",
        Severity::Error,
        "Alignment",
    ));
    // Chaque tête vidéo mesurée, comptée depuis le début de la Period.
    let mut heads: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            ControlEvent::Alignment {
                seq,
                variant,
                first_pts,
                frame_duration,
            } => Some((*variant, *seq, first_pts.unwrap(), frame_duration.unwrap())),
            _ => None,
        })
        .collect();
    heads.sort_unstable();
    let mut want = Vec::new();
    for v in 0..2 {
        for k in 0..6u32 {
            let late = if (v, k) == (1, 2) { 18_000 } else { 0 };
            want.push((v, u64::from(k), i64::from(k) * 180_000 + late, 3_600));
        }
    }
    assert_eq!(heads, want);

    // Sans `segmentAlignment` : avertissement. Tolérance réglée au-delà de l'écart : rien.
    let env2 = env(TEMPLATE, &[(r#" segmentAlignment="true""#, "")]);
    env2.patch("seg-1-3.m4s", |b| shift_tfdt(b, 0, SHIFT));
    check(only(
        &env2.faults(),
        "dash-segment-misaligned",
        Severity::Warning,
        "Alignment",
    ));
    let wide = ControlOptions {
        align_tolerance_ms: 250.0,
        ..ControlOptions::default()
    };
    assert_eq!(ids(&faults(&env2.events_with(&wide, &|_| ()))), [""; 0]);

    // Segment 3 absent de la base : jugé d'après ses voisins.
    let msgs = env("dash_faults", &[]).faults();
    let mut found = ids(&msgs);
    found.sort_unstable();
    assert_eq!(
        found,
        [
            "dash-codecs-mismatch",
            "dash-resolution-mismatch",
            "dash-segment-misaligned",
            "dash-segment-unreachable",
        ],
        "{msgs:#?}"
    );
    let m = msgs
        .iter()
        .find(|m| m.id == "dash-segment-misaligned")
        .unwrap();
    assert_eq!(m.severity, Severity::Error);
    check(m);
}

/// Un décalage qui dure est un seul défaut.
#[covers("DASH.CHECK.06")]
#[test]
fn constant_shift_is_one_message() {
    let env = env(TEMPLATE, &[]);
    for k in 2..=6 {
        env.patch(&format!("seg-1-{k}.m4s"), |b| shift_tfdt(b, 0, SHIFT));
    }
    let msgs = env.faults();
    let m = only(
        &msgs,
        "dash-segment-misaligned",
        Severity::Error,
        "Alignment",
    );
    assert_eq!((uint(m, "segment"), uint(m, "count")), (Some(2), Some(5)));
}

/// Un écart qui grandit à chaque segment est un seul défaut, qui dit jusqu'où il va.
#[covers("DASH.CHECK.06")]
#[test]
fn a_growing_shift_is_one_message() {
    let env = env(TEMPLATE, &[]);
    for k in 2..=6 {
        let by = SHIFT * (k - 1);
        env.patch(&format!("seg-1-{k}.m4s"), |b| shift_tfdt(b, 0, by));
    }
    let msgs = env.faults();
    let m = only(
        &msgs,
        "dash-segment-misaligned",
        Severity::Error,
        "Alignment",
    );
    assert_eq!((uint(m, "segment"), uint(m, "count")), (Some(2), Some(5)));
    let said = (text(m, "offset_ms"), text(m, "steady"), text(m, "worst_ms"));
    assert_eq!(said, ("200.0", "false", "1000.0"));
}

/// MPD `s` dont la Representation `rep` annonce son segment 3 (rang 2) 200 ms plus tard.
fn late_timeline(s: &str, rep: u32) -> String {
    let rep = s.find(&format!(r#"<Representation id="{rep}""#)).unwrap();
    let from = rep + s[rep..].find("<SegmentTimeline>").unwrap();
    let to = from + s[from..].find("</SegmentTimeline>").unwrap();
    let timeline = r#"<SegmentTimeline><S t="0" d="25600" r="1"/><S t="53760" d="23040"/><S d="25600" r="2"/>"#;
    format!("{}{timeline}{}", &s[..from], &s[to..])
}

#[covers("DASH.CHECK.06")]
#[test]
fn declared_timelines_differ_no_request() {
    // 2e Representation vidéo : segment 3 (rang 2) annoncé 200 ms plus tard, comme son `tfdt`.
    let env = env("dash_timeline_number", &[]);
    env.patch("manifest.mpd", |b| {
        let s = String::from_utf8(b.clone()).unwrap();
        *b = late_timeline(&s, 1).into_bytes();
    });
    env.patch("seg-1-3.m4s", |b| shift_tfdt(b, 0, SHIFT));
    let events = env.events_with(&ControlOptions::default(), &|e| {
        if matches!(e, ControlEvent::Message(m) if m.id == "dash-segment-misaligned") {
            let asked = env.server.requests();
            assert!(
                asked.iter().all(|(_, p, _)| p == "/manifest.mpd"),
                "{asked:?}"
            );
        }
    });
    let msgs = faults(&events);
    // Dit une fois : la mesure le confirme.
    let m = only(
        &msgs,
        "dash-segment-misaligned",
        Severity::Error,
        "Alignment",
    );
    assert_eq!((uint(m, "segment"), uint(m, "variant")), (Some(3), Some(1)));
    assert_eq!(
        (text(m, "offset_ms"), text(m, "declared")),
        ("200.0", "true")
    );
}

/// Sous-segments d'un `SegmentBase` : attributs `subsegment…`, `sidx` puis têtes.
#[covers("DASH.CHECK.06", "DASH.CHECK.07")]
#[test]
fn subsegments_of_a_single_file() {
    let env1 = env("dash_single_file", &[]);
    env1.patch("manifest-stream1.mp4", |b| shift_tfdt(b, 2, SHIFT));
    let msgs = env1.faults();
    let m = only(
        &msgs,
        "dash-segment-misaligned",
        Severity::Warning,
        "Alignment",
    );
    assert_eq!((uint(m, "segment"), uint(m, "variant")), (Some(2), Some(1)));
    assert_eq!(text(m, "declared"), "false");

    let sub = r#" segmentAlignment="true" subsegmentAlignment="true" subsegmentStartsWithSAP="1""#;
    let env2 = env("dash_single_file", &[(r#" segmentAlignment="true""#, sub)]);
    env2.patch("manifest-stream1.mp4", |b| shift_tfdt(b, 2, SHIFT));
    env2.patch("manifest-stream0.mp4", |b| drop_first_sample(b, 4));
    let mut msgs = env2.faults();
    msgs.sort_by_key(|m| m.id);
    let found: Vec<_> = msgs
        .iter()
        .map(|m| (m.id, m.severity, uint(m, "segment"), uint(m, "variant")))
        .collect();
    assert_eq!(
        found,
        [
            ("dash-segment-misaligned", Severity::Error, Some(2), Some(1)),
            ("dash-segment-not-sap", Severity::Error, Some(4), Some(0)),
        ]
    );
}

/// Serveur sans `Range` et session sans cache de fichiers : les têtes du fichier ne sont pas
/// redemandées une à une, et c'est dit.
#[covers("DASH.CHECK.06")]
#[test]
fn single_file_without_ranges_is_said() {
    let env = env("dash_single_file", &[]);
    env.server.fault("*", Fault::NoRange);
    let msgs = env.faults();
    let m = only(
        &msgs,
        "dash-control-capped",
        Severity::Warning,
        "Reachability",
    );
    assert_eq!((text(m, "what"), uint(m, "skipped")), ("heads", Some(2)));
}

// ------------------------------------------------------------------ point d'accès

#[covers("DASH.CHECK.07")]
#[test]
fn not_sap() {
    let spoil = |env: &Env| {
        env.patch("seg-0-2.m4s", |b| drop_first_sample(b, 0));
        env.patch("seg-0-5.m4s", |b| drop_first_sample(b, 0));
    };
    let env1 = env(TEMPLATE, &[]);
    spoil(&env1);
    let msgs = env1.faults();
    let m = only(&msgs, "dash-segment-not-sap", Severity::Error, "Alignment");
    assert_eq!((uint(m, "segment"), uint(m, "variant")), (Some(2), Some(0)));
    assert_eq!(
        (uint(m, "declared"), uint(m, "measured")),
        (Some(1), Some(0))
    );
    assert_eq!(uint(m, "count"), Some(2));
    let env2 = env(TEMPLATE, &[(r#" startWithSAP="1""#, "")]);
    spoil(&env2);
    assert_eq!(ids(&env2.faults()), [""; 0]);
}

// ------------------------------------------------------------------ déclaré contre mesuré

#[covers("DASH.CHECK.08")]
#[test]
fn declared_vs_head() {
    let one = |name: &str, from: &str, to: &str, id: &str| {
        let msgs = env(name, &[(from, to)]).faults();
        let m = only(&msgs, id, Severity::Warning, "Declared");
        assert_eq!(uint(m, "variant"), Some(0));
        m.clone()
    };
    let codecs = (r#"codecs="avc1.64001e""#, r#"codecs="avc1.64001F""#);
    let m = one(TEMPLATE, codecs.0, codecs.1, "dash-codecs-mismatch");
    assert_eq!(
        (text(&m, "declared"), text(&m, "codec")),
        ("avc1.64001F", "avc1")
    );
    assert_eq!(
        (uint(&m, "profile"), uint(&m, "level")),
        (Some(100), Some(30))
    );
    let size = (r#"width="640""#, r#"width="720""#);
    let m = one(TEMPLATE, size.0, size.1, "dash-resolution-mismatch");
    assert_eq!(
        (text(&m, "declared"), text(&m, "measured")),
        ("720x360", "640x360")
    );
    let sar = (r#"sar="1:1""#, r#"sar="4:3""#);
    let m = one(TEMPLATE, sar.0, sar.1, "dash-sar-mismatch");
    assert_eq!((text(&m, "declared"), text(&m, "measured")), ("4:3", "1:1"));
    // `@frameRate` de l'`AdaptationSet` : les deux Representations.
    let msgs = env(TEMPLATE, &[(r#"frameRate="25/1""#, r#"frameRate="30""#)]).faults();
    assert_eq!(ids(&msgs), ["dash-framerate-mismatch"; 2]);
    assert_eq!(
        (text(&msgs[0], "declared"), text(&msgs[0], "measured")),
        ("30", "25")
    );

    // MPEG-2 TS : mêmes règles, d'après la tête du 1er segment.
    let ts = "dash_ts";
    one(ts, "avc1.64001e,", "avc1.640028,", "dash-codecs-mismatch");
    one(
        ts,
        r#"height="360""#,
        r#"height="352""#,
        "dash-resolution-mismatch",
    );
    let msgs = env(
        ts,
        &[(r#"mimeType="video/mp2t""#, r#"mimeType="video/mp4""#)],
    )
    .faults();
    assert_eq!(ids(&msgs), ["dash-mime-mismatch"; 2], "{msgs:#?}");
    assert_eq!(
        (msgs[0].severity, msgs[0].sub_family),
        (Severity::Error, "Declared")
    );
    assert_eq!(
        (text(&msgs[0], "declared"), text(&msgs[0], "measured")),
        ("video/mp4", "mp2t")
    );
}

/// MPD propres du corpus : aucun message de tête.
#[covers(
    "DASH.CHECK.06",
    "DASH.CHECK.07",
    "DASH.CHECK.08",
    "DASH.CHECK.10",
    "DASH.ENC.01"
)]
#[test]
fn clean_corpus_has_no_head_message() {
    for name in [
        TEMPLATE,
        "dash_timeline_number",
        "dash_list",
        "dash_single_file",
        "dash_events",
        "dash_ts",
        "dash_multiperiod",
        "dash_protected",
    ] {
        let msgs = env(name, &[]).faults();
        assert!(msgs.is_empty(), "{name} : {msgs:#?}");
    }
}

// ------------------------------------------------------------------ inits

/// Profil de l'`avcC` de l'init `name` passé de High à Main.
fn main_profile(env: &Env, name: &str) {
    env.patch(name, |b| {
        let at = b.windows(4).position(|w| w == b"avcC").expect("avcC");
        assert_eq!(b[at + 5], 100);
        b[at + 5] = 77;
    });
}

#[covers("DASH.CHECK.10")]
#[test]
fn bitstream_switching_inits() {
    let incompatible = |edits: &[(&str, &str)]| {
        let env = env(TEMPLATE, edits);
        main_profile(&env, "init-1.m4s");
        let mut msgs = env.faults();
        msgs.retain(|m| m.id == "dash-bitstream-switching-incompatible");
        msgs
    };
    let msgs = incompatible(&[]);
    let id = "dash-bitstream-switching-incompatible";
    let m = only(&msgs, id, Severity::Warning, "Declared");
    assert_eq!(text(m, "codecs"), "avc1.64001e,avc1.4d000c");
    assert_eq!(text(m, "path"), "Period[0]/AdaptationSet[0]");
    assert_eq!(uint(m, "variant"), None);
    assert_eq!(
        ids(&incompatible(&[(r#" bitstreamSwitching="true""#, "")])),
        [""; 0]
    );
    // Déjà dit à l'ouverture d'après `@codecs`.
    assert_eq!(
        ids(&incompatible(&[("avc1.64000c", "avc1.4d000c")])),
        [""; 0]
    );
}

#[covers("DASH.ENC.01")]
#[test]
fn kid_and_protection_mismatch() {
    let kid = "01234567-89ab-cdef-0123-456789abcdef";
    let other = "11111111-89ab-cdef-0123-456789abcdef";
    let env1 = env("dash_protected", &[(kid, other)]);
    let msgs = env1.faults();
    let m = only(&msgs, "dash-kid-mismatch", Severity::Error, "Protection");
    assert_eq!((text(m, "declared"), text(m, "measured")), (other, kid));
    assert_eq!(uint(m, "variant"), Some(0));

    let cp = format!(
        r#"<ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc" cenc:default_KID="{kid}" xmlns:cenc="urn:mpeg:cenc:2013"/><Representation id="2""#
    );
    let msgs = env(TEMPLATE, &[(r#"<Representation id="2""#, &cp)]).faults();
    let m = only(
        &msgs,
        "dash-protection-mismatch",
        Severity::Warning,
        "Protection",
    );
    assert_eq!(
        (text(m, "declared"), uint(m, "rendition")),
        ("true", Some(0))
    );

    // L'inverse : init chiffré, rien de déclaré.
    let env2 = env("dash_protected", &[]);
    env2.patch("manifest.mpd", |b| {
        let mut s = String::from_utf8(b.clone()).unwrap();
        while let Some(at) = s.find("<ContentProtection") {
            let end = at + s[at..].find('>').unwrap();
            let to = if s[..end].ends_with('/') {
                end + 1
            } else {
                let close = "</ContentProtection>";
                at + s[at..].find(close).unwrap() + close.len()
            };
            s.replace_range(at..to, "");
        }
        *b = s.into_bytes();
    });
    let msgs = env2.faults();
    assert_eq!(ids(&msgs), ["dash-protection-mismatch"; 2], "{msgs:#?}");
    assert!(msgs.iter().all(|m| text(m, "declared") == "false"));
}

// ------------------------------------------------------------------ requêtes

/// Une lecture par segment et par init ; `HEAD` seulement si la réponse tait la taille, sans
/// fausser le débit.
#[covers("DASH.CHECK.05", "DASH.CHECK.09")]
#[test]
fn one_request_per_segment() {
    let measured = |events: &[ControlEvent]| {
        let mut all: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                ControlEvent::Message(m) if m.id == "dash-bandwidth-measured" => {
                    Some((uint(m, "variant"), uint(m, "measured")))
                }
                _ => None,
            })
            .collect();
        all.sort_unstable();
        all
    };
    let plain = env(TEMPLATE, &[]);
    let known = measured(&plain.events());
    let quiet = env(TEMPLATE, &[]);
    quiet.server.fault("*", Fault::NoTotal);
    let events = quiet.events();
    assert_eq!(ids(&faults(&events)), [""; 0]);
    assert_eq!((known.len(), measured(&events)), (3, known));
    for rep in 0..3 {
        assert_eq!(plain.count("GET", &format!("/init-{rep}.m4s")), 1);
        for k in 1..=6 {
            let path = format!("/seg-{rep}-{k}.m4s");
            assert_eq!(
                (plain.count("HEAD", &path), plain.count("GET", &path)),
                (0, 1)
            );
            assert_eq!(
                (quiet.count("HEAD", &path), quiet.count("GET", &path)),
                (1, 1)
            );
        }
    }
}

/// Segments sans `init` lisible : son absence est dite, rien d'autre.
#[covers("DASH.CHECK.05", "DASH.CHECK.08")]
#[test]
fn missing_init_is_the_only_message() {
    let env = env(TEMPLATE, &[]);
    std::fs::remove_file(env.dir.path().join("init-0.m4s")).unwrap();
    let msgs = env.faults();
    only(
        &msgs,
        "dash-init-unreachable",
        Severity::Error,
        "Reachability",
    );
}

/// Segment servi sans un octet (vidéo lue par sa tête, son sondé par `HEAD`), init qui n'est pas un
/// MP4 (page d'erreur en 200) : dits, avec leur adresse.
#[covers("DASH.CHECK.05")]
#[test]
fn empty_segment_and_unreadable_init_are_said() {
    let env1 = env(TEMPLATE, &[]);
    env1.patch("seg-0-2.m4s", Vec::clear);
    let msgs = env1.faults();
    let m = only(&msgs, "dash-segment-empty", Severity::Error, "Reachability");
    assert_eq!((uint(m, "segment"), uint(m, "variant")), (Some(2), Some(0)));
    assert!(text(m, "uri").ends_with("/seg-0-2.m4s"));

    // Timeline : le son n'a que sa présence de sondée.
    let env2 = env("dash_timeline_number", &[]);
    env2.patch("seg-2-1.m4s", Vec::clear);
    let msgs = env2.faults();
    let m = only(&msgs, "dash-segment-empty", Severity::Error, "Reachability");
    assert_eq!(
        (uint(m, "segment"), uint(m, "rendition")),
        (Some(1), Some(0))
    );

    let env3 = env(TEMPLATE, &[]);
    env3.patch("init-0.m4s", |b| {
        *b = b"<!DOCTYPE html><html><body>Connexion</body></html>".to_vec();
    });
    let msgs = env3.faults();
    let m = only(
        &msgs,
        "dash-init-unreadable",
        Severity::Error,
        "Reachability",
    );
    assert!(text(m, "uri").ends_with("/init-0.m4s"));
    assert_eq!(uint(m, "variant"), Some(0));
}

/// Segments chiffrés entiers (`sea`) : l'init en clair n'est pas une contradiction, un init illisible
/// est attendu.
#[covers("DASH.ENC.01")]
#[test]
fn whole_segment_encryption_is_not_judged() {
    let sea = r#"<ContentProtection schemeIdUri="urn:mpeg:dash:sea:2012"/><Representation id="0""#;
    let env = env(TEMPLATE, &[(r#"<Representation id="0""#, sea)]);
    assert_eq!(ids(&env.faults()), [""; 0]);
    env.patch("init-0.m4s", |b| b.reverse());
    assert_eq!(ids(&env.faults()), [""; 0]);

    // Init en clair dont une piste est chiffrée : la contradiction, elle, se lit.
    let env = crate::env("dash_protected", &[]);
    env.patch("manifest.mpd", |b| {
        let mut s = String::from_utf8(b.clone()).unwrap();
        while let Some(at) = s.find("<ContentProtection") {
            let end = at + s[at..].find("</ContentProtection>").unwrap();
            s.replace_range(at..end + "</ContentProtection>".len(), "");
        }
        let sea = r#"<ContentProtection schemeIdUri="urn:mpeg:dash:sea:2012"/><Representation "#;
        *b = s.replace("<Representation ", sea).into_bytes();
    });
    let msgs = env.faults();
    assert_eq!(ids(&msgs), ["dash-protection-mismatch"; 2], "{msgs:#?}");
    assert!(msgs.iter().all(|m| text(m, "declared") == "false"));
}

/// Segment qui commence par un point de reprise HEVC approché : pas un point d'accès, même du
/// type 3 qu'annonce le MPD.
#[covers("DASH.CHECK.07")]
#[test]
fn approximate_recovery_point_is_not_a_sap() {
    let env = env("dash_ts", &[(r#"startWithSAP="1""#, r#"startWithSAP="3""#)]);
    env.patch("v0/seg2.ts", |b| {
        *b = segment_from_picture("hevc_recovery", 25);
    });
    let mut msgs = env.faults();
    // Les dates du segment, prises à un autre flux, sont sans rapport.
    msgs.retain(|m| m.id != "dash-segment-misaligned");
    let m = only(&msgs, "dash-segment-not-sap", Severity::Error, "Alignment");
    assert_eq!(
        (uint(m, "declared"), uint(m, "measured")),
        (Some(3), Some(0))
    );
}

/// Images chiffrées : jugées sur les seuls en-têtes de boîtes. Une image dite non synchrone n'est
/// pas un point d'accès de type 1 ou 2 ; elle peut en être un de type 3, que ses octets chiffrés
/// cachent : rien n'est dit.
#[covers("DASH.CHECK.07", "DASH.ENC.01")]
#[test]
fn encrypted_pictures_judged_by_their_boxes_only() {
    let spoiled = |edits: &[(&str, &str)]| {
        let env = env("dash_protected", edits);
        env.patch("seg-0-2.m4s", |b| drop_first_sample(b, 0));
        env.faults()
    };
    let msgs = spoiled(&[]);
    let m = only(&msgs, "dash-segment-not-sap", Severity::Error, "Alignment");
    assert_eq!(
        (uint(m, "segment"), uint(m, "measured")),
        (Some(2), Some(0))
    );
    let three = (r#"startWithSAP="1""#, r#"startWithSAP="3""#);
    assert_eq!(ids(&spoiled(&[three])), [""; 0]);
}

/// Segments qui portent leur init : mêmes contrôles, d'après leur `moov`.
#[covers("DASH.CHECK.06", "DASH.CHECK.07", "DASH.CHECK.08", "DASH.CHECK.10")]
#[test]
fn self_initialized_segments() {
    let attr = r#" initialization="init-$RepresentationID$.m4s""#;
    let env = env(
        TEMPLATE,
        &[(attr, ""), (attr, ""), ("avc1.64001e", "avc1.64001f")],
    );
    main_profile(&env, "init-1.m4s");
    for rep in 0..2 {
        let init = std::fs::read(env.dir.path().join(format!("init-{rep}.m4s"))).unwrap();
        for k in 1..=6 {
            env.patch(&format!("seg-{rep}-{k}.m4s"), |b| {
                if (rep, k) == (1, 4) {
                    shift_tfdt(b, 0, SHIFT);
                }
                if (rep, k) == (0, 3) {
                    drop_first_sample(b, 0);
                }
                b.splice(..0, init.iter().copied());
            });
        }
    }
    let mut found: Vec<_> = env
        .faults()
        .iter()
        .map(|m| (m.id, uint(m, "variant"), uint(m, "segment")))
        .collect();
    found.sort_unstable();
    assert_eq!(
        found,
        [
            ("dash-bitstream-switching-incompatible", None, None),
            ("dash-codecs-mismatch", Some(0), None),
            ("dash-codecs-mismatch", Some(1), None),
            ("dash-segment-misaligned", Some(1), Some(4)),
            ("dash-segment-not-sap", Some(0), Some(3)),
        ]
    );
}

// ------------------------------------------------------------------ contrôles qui ne doivent pas se taire

/// `@startWithSAP` d'une `Representation` : lu, et préféré à celui de l'`AdaptationSet`.
#[covers("DASH.CHECK.07")]
#[test]
fn start_with_sap_of_a_representation() {
    let set = r#" startWithSAP="1""#;
    let rep = |n: u32| format!(r#"<Representation id="{n}""#);
    let with = |n: u32, v: u32| format!(r#"<Representation id="{n}" startWithSAP="{v}""#);
    let judged = |edits: &[(&str, &str)]| {
        let env = env(TEMPLATE, edits);
        env.patch("seg-0-2.m4s", |b| drop_first_sample(b, 0));
        env.patch("seg-1-2.m4s", |b| drop_first_sample(b, 0));
        let msgs = env.faults();
        let m = only(&msgs, "dash-segment-not-sap", Severity::Error, "Alignment");
        (uint(m, "variant"), uint(m, "declared"))
    };
    // Sur la 2e seule.
    let one = judged(&[(set, ""), (&rep(1), &with(1, 2))]);
    assert_eq!(one, (Some(1), Some(2)));
    // Aux deux niveaux : la 1re n'annonce rien (0), la 2e hérite.
    assert_eq!(judged(&[(&rep(0), &with(0, 0))]), (Some(1), Some(1)));
}

/// `SegmentBase` sans `@indexRange` ni `Initialization` : init et index lus depuis le début.
#[covers("DASH.CHECK.06", "DASH.CHECK.07", "DASH.CHECK.08")]
#[test]
fn single_file_without_declared_ranges() {
    let init = r#"<Initialization range="0-800" />"#;
    let index = r#" indexRange="801-912""#;
    let edits = [
        (init, ""),
        (index, ""),
        (init, ""),
        (index, ""),
        ("avc1.64001e", "avc1.64001f"),
    ];
    let env = env("dash_single_file", &edits);
    env.patch("manifest-stream1.mp4", |b| shift_tfdt(b, 2, SHIFT));
    env.patch("manifest-stream0.mp4", |b| drop_first_sample(b, 0));
    let mut found: Vec<_> = env
        .faults()
        .iter()
        .map(|m| (m.id, uint(m, "variant"), uint(m, "segment")))
        .collect();
    found.sort_unstable();
    assert_eq!(
        found,
        [
            ("dash-codecs-mismatch", Some(0), None),
            ("dash-segment-misaligned", Some(1), Some(2)),
            ("dash-segment-not-sap", Some(0), Some(0)),
        ]
    );
}

/// 1re tranche loin dans le segment : la lecture continue jusqu'à 512 Kio, puis le dit ; rien de plus
/// n'est lu si aucun point d'accès n'est annoncé.
#[covers("DASH.CHECK.07")]
#[test]
fn first_slice_far_from_the_segment_start() {
    let wide = (r#"bandwidth="1000000""#, r#"bandwidth="9000000""#);
    let far = |edits: &[(&str, &str)], gap: u32, spoil: bool| {
        let env = env(TEMPLATE, edits);
        env.patch("seg-0-2.m4s", |b| {
            if spoil {
                drop_first_sample(b, 0);
            }
            push_media(b, gap);
        });
        let msgs = env.faults();
        (msgs, env.count("GET", "/seg-0-2.m4s"))
    };
    let (msgs, reads) = far(&[wide], 100_000, true);
    let m = only(&msgs, "dash-segment-not-sap", Severity::Error, "Alignment");
    assert_eq!((uint(m, "segment"), uint(m, "variant")), (Some(2), Some(0)));
    assert_eq!(reads, 2);
    assert_eq!(ids(&far(&[wide], 100_000, false).0), [""; 0]);

    let (msgs, reads) = far(&[wide], 600_000, true);
    let m = only(
        &msgs,
        "dash-control-capped",
        Severity::Warning,
        "Reachability",
    );
    assert_eq!(
        (text(m, "what"), uint(m, "skipped")),
        ("head_bytes", Some(1))
    );
    assert_eq!(uint(m, "limit"), Some(512 << 10));
    assert_eq!(reads, 4);

    let quiet = [wide, (r#" startWithSAP="1""#, "")];
    let (msgs, reads) = far(&quiet, 600_000, true);
    assert_eq!((ids(&msgs).len(), reads), (0, 1));
}

/// Ajoute une 3e Representation vidéo (variante 2), copie de la 2e, à la fixture `name`.
fn third(name: &str) -> Env {
    let env = env(name, &[]);
    env.patch("manifest.mpd", |b| {
        let s = String::from_utf8(b.clone()).unwrap();
        let from = s.find(r#"<Representation id="1""#).unwrap();
        let end = "</Representation>";
        let to = from + s[from..].find(end).unwrap() + end.len();
        let copy = s[from..to]
            .replace(r#"id="1""#, r#"id="3""#)
            .replace(r#"bandwidth="400000""#, r#"bandwidth="400001""#);
        *b = format!("{}{copy}{}", &s[..to], &s[to..]).into_bytes();
    });
    let at = |n: &str| env.dir.path().join(n);
    std::fs::copy(at("init-1.m4s"), at("init-3.m4s")).unwrap();
    for k in 1..=6 {
        std::fs::copy(at(&format!("seg-1-{k}.m4s")), at(&format!("seg-3-{k}.m4s"))).unwrap();
    }
    env
}

/// 1re Representation sans tête lisible : la suivante sert de base, que l'échec soit immédiat ou
/// qu'il arrive après toutes les autres lectures.
#[covers("DASH.CHECK.06")]
#[test]
fn next_readable_representation_is_the_base() {
    for slow in [false, true] {
        let env = third(TEMPLATE);
        std::fs::remove_file(env.dir.path().join("init-0.m4s")).unwrap();
        env.patch("seg-3-3.m4s", |b| shift_tfdt(b, 0, SHIFT));
        if slow {
            env.server.fault("/init-0.m4s", Fault::Hold);
        }
        let heads = std::cell::Cell::new(0);
        let events = env.events_with(&ControlOptions::default(), &|e| {
            if let ControlEvent::Alignment { .. } = e {
                heads.set(heads.get() + 1);
                if slow && heads.get() == 12 {
                    env.server.clear_faults("/init-0.m4s");
                }
            }
        });
        let msgs = faults(&events);
        assert_eq!(
            ids(&msgs),
            ["dash-init-unreachable", "dash-segment-misaligned"],
            "{msgs:#?}"
        );
        let m = &msgs[1];
        assert_eq!((uint(m, "variant"), uint(m, "base")), (Some(2), Some(1)));
        // De quoi former la table du moteur : groupes avant toute tête, puis la base retenue.
        let told: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                ControlEvent::AlignmentGroups(g) => Some(format!("{g:?}")),
                ControlEvent::AlignmentBase { variant, .. } => Some(format!("base {variant}")),
                _ => None,
            })
            .collect();
        assert_eq!(told, ["[[0, 1, 2]]", "base 1"]);
        assert_eq!(
            (uint(m, "segment"), text(m, "offset_ms")),
            (Some(3), "200.0")
        );
    }
}

/// Écart déjà dit d'après les instants déclarés : la mesure faite contre une autre base ne le redit
/// pas.
#[covers("DASH.CHECK.06")]
#[test]
fn declared_offset_not_repeated_against_another_base() {
    let env = third("dash_timeline_number");
    std::fs::remove_file(env.dir.path().join("init-0.m4s")).unwrap();
    env.patch("manifest.mpd", |b| {
        let s = String::from_utf8(b.clone()).unwrap();
        *b = late_timeline(&s, 1).into_bytes();
    });
    env.patch("seg-1-3.m4s", |b| shift_tfdt(b, 0, SHIFT));
    let mut msgs = env.faults();
    msgs.retain(|m| m.id == "dash-segment-misaligned");
    let m = only(
        &msgs,
        "dash-segment-misaligned",
        Severity::Error,
        "Alignment",
    );
    assert_eq!((uint(m, "variant"), uint(m, "base")), (Some(1), Some(0)));
    assert_eq!(text(m, "declared"), "true");
}

/// Messages d'une fixture où le segment `gone` manque à la 2e Representation, `shifts` =
/// (Representation, segment, ticks) appliqués.
fn without_segment(gone: u32, shifts: &[(u32, u32, i64)]) -> Vec<Message> {
    let env = env(TEMPLATE, &[]);
    for (rep, k, ticks) in shifts {
        env.patch(&format!("seg-{rep}-{k}.m4s"), |b| shift_tfdt(b, 0, *ticks));
    }
    std::fs::remove_file(env.dir.path().join(format!("seg-1-{gone}.m4s"))).unwrap();
    env.faults()
}

/// Coupe réelle à 1,92 s pour 2 s annoncées, la même dans les deux Representations : un segment
/// absent n'a pas de début mesuré, il est seulement injoignable.
#[covers("DASH.CHECK.05", "DASH.CHECK.06")]
#[test]
fn missing_segment_is_not_misaligned() {
    let msgs = without_segment(2, &[(0, 2, -1_024), (1, 2, -1_024)]);
    let id = "dash-segment-unreachable";
    let m = only(&msgs, id, Severity::Error, "Reachability");
    assert_eq!((uint(m, "variant"), uint(m, "segment")), (Some(1), Some(2)));
}

/// Segment décalé dans la base, absent de l'autre : aucun écart pour le segment absent.
#[covers("DASH.CHECK.05", "DASH.CHECK.06")]
#[test]
fn missing_segment_against_a_shifted_base() {
    let msgs = without_segment(3, &[(0, 3, SHIFT)]);
    let id = "dash-segment-unreachable";
    only(&msgs, id, Severity::Error, "Reachability");
}

/// Décalage durable : le segment absent n'est pas dans `count`.
#[covers("DASH.CHECK.06")]
#[test]
fn missing_segment_is_not_counted() {
    let shifts = [2, 3, 5, 6].map(|k| (1, k, SHIFT));
    let mut msgs = without_segment(4, &shifts);
    msgs.retain(|m| m.id == "dash-segment-misaligned");
    let count: Option<u64> = msgs.iter().map(|m| uint(m, "count")).sum();
    assert_eq!(count, Some(4), "{msgs:#?}");
}
