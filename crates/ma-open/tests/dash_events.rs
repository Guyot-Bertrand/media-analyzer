//! Événements d'un MPD et cohérence des flux d'événements d'une Representation (`DASH.EVENT.01`,
//! `DASH.EVENT.02`) : `EventStream` d'une Period ou d'un `AdaptationSet` placés sur la chaîne
//! analysée, `InbandEventStream` déclarés contre `emsg` relevés, à la fin de l'indexation. Tout
//! passe par le serveur de test local.

#[path = "common/dash.rs"]
mod dash;

use std::fmt::Write as _;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use dash::{Env, env_at, stored, wait_end};
use ma_core::{Family, Param, Severity};
use ma_open::MediaFile;
use ma_open::ott::{MAX_MANIFEST_EVENTS, VariantRef, dash_event_frame};
use ma_store::{EventKind, EventRow, EventSource, MAX_EVENT_PAYLOAD, ReadLane, StoredMessage};
use ma_testkit::bmff::EmsgSpec;
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::http::Fault;
use ma_trace::covers;

const SCTE35_BIN: &str = "urn:scte:scte35:2013:bin";
const SCTE35_XML: &str = "urn:scte:scte35:2013:xml";
const ID3: &str = "https://aomedia.org/emsg/ID3";
/// `InbandEventStream` de `dash_events`.
const INBAND: &str = r#"<InbandEventStream schemeIdUri="urn:scte:scte35:2013:bin" value="" />"#;

fn replace(from: &str, to: &str) -> MpdEdit {
    MpdEdit::Replace {
        from: from.to_owned(),
        to: to.to_owned(),
    }
}

/// `dash_events` avec `edits`, servi.
fn edited(edits: Vec<MpdEdit>) -> Env {
    let mut spec = DashSpec::new("dash_events");
    spec.edits = edits;
    env_at(DashFixture::build(&spec).dir)
}

/// `dash_events` dont les `Event` de l'`EventStream` sont `events` (`attrs` : ses attributs).
fn with_stream(attrs: &str, events: &str) -> Env {
    let text = std::fs::read_to_string(ma_testkit::corpus_file("dash_events")).unwrap();
    let from = text.find("<EventStream").unwrap();
    let end = "</EventStream>";
    let to = text.find(end).unwrap() + end.len();
    edited(vec![replace(
        &text[from..to],
        &format!("<EventStream {attrs}>{events}</EventStream>"),
    )])
}

fn emsg(scheme: &str, id: u32, data: &[u8]) -> EmsgSpec {
    EmsgSpec {
        version: 1,
        scheme: scheme.to_owned(),
        value: String::new(),
        timescale: 1000,
        time: 5000,
        duration: 100,
        id,
        data: data.to_vec(),
        before_fragment: 0,
    }
}

/// Événements du MPD relevés dans la base.
fn events(m: &dyn MediaFile) -> Vec<EventRow> {
    m.store().flush().unwrap();
    let mut rows = m.store().events(ReadLane::Query, 1, 100_000, None).unwrap();
    rows.retain(|e| e.kind == EventKind::DashEvent);
    rows
}

fn of_dash(msgs: Vec<StoredMessage>, ids: &[&str]) -> Vec<StoredMessage> {
    msgs.into_iter()
        .filter(|m| ids.contains(&m.id.as_str()))
        .collect()
}

/// Messages de cohérence, et leur borne.
fn coherence(m: &dyn MediaFile) -> Vec<StoredMessage> {
    let ids = [
        "dash-inband-unused",
        "dash-emsg-undeclared",
        "dash-findings-capped",
    ];
    of_dash(stored(m), &ids)
}

fn text<'m>(m: &'m StoredMessage, name: &str) -> Option<&'m str> {
    m.params.iter().find_map(|(k, v)| match v {
        Param::Text(t) if k == name => Some(t.as_str()),
        _ => None,
    })
}

fn uint(m: &StoredMessage, name: &str) -> Option<u64> {
    m.params.iter().find_map(|(k, v)| match v {
        Param::UInt(n) if k == name => Some(*n),
        _ => None,
    })
}

/// Ligne (à partir de 1) de la 1re occurrence de `needle` dans le MPD servi.
fn line_of(env: &Env, needle: &str) -> u32 {
    let mpd = std::fs::read_to_string(env.dir.path().join("manifest.mpd")).unwrap();
    let at = mpd.lines().position(|l| l.contains(needle)).unwrap();
    u32::try_from(at + 1).unwrap()
}

// ------------------------------------------------------------------ EventStream

/// Les deux `Event` de `dash_events` : source, instant, durée, segment, image de cet instant.
#[covers("DASH.EVENT.01", "SEG.EVENT.02")]
#[test]
fn event_stream_events() {
    let env = edited(Vec::new());
    let m = env.manifest();
    let v = env.indexed(&m, 0);
    let ev = events(&*v);
    assert_eq!(ev.len(), 2, "{ev:#?}");
    let table = v.ott().unwrap().table.clone().unwrap();
    let video = v.videos()[0].id;
    for (n, (e, (start, segment))) in (0u32..).zip(ev.iter().zip([(3.0, 1), (8.0, 4)])) {
        let id = (n + 1).to_string();
        let line = line_of(&env, &format!("<Event presentationTime=\"{start}000\""));
        assert_eq!(
            e.source,
            EventSource::DashEvent {
                period: 0,
                stream: 0,
                event: n,
                line
            }
        );
        assert_eq!((e.time_s, e.duration_s), (Some(start), Some(2.0)));
        assert_eq!((e.segment, e.placed), (Some(segment), true));
        assert_eq!(e.scheme.as_deref(), Some(SCTE35_XML));
        assert_eq!((e.id.as_deref(), &e.value), (Some(id.as_str()), &None));
        assert_eq!((e.timescale, e.payload_len), (Some(1000), 0));
        // Image attendue : celle qui porte cet instant (25 i/s) est dans le segment de l'événement.
        #[allow(clippy::cast_possible_truncation)]
        let time = (start * 90_000.0) as i64;
        let frame = v.frame_at_time(video, 0, time).unwrap().unwrap();
        let info = v.frame_info(video, frame).unwrap().unwrap();
        // PTS du flux : le décalage de composition, que l'edit list retire, est celui de l'image 0.
        let first = v.frame_info(video, 0).unwrap().unwrap().pts.unwrap();
        assert_eq!(info.pts, Some(first + time));
        assert_eq!(table.locate(info.offset), e.segment);
    }
}

/// Chaque Period a son origine ; les `EventStream` d'un `AdaptationSet` suivent ceux de la Period
/// dans les rangs ; `presentationTimeOffset` est retiré.
#[covers("DASH.EVENT.01")]
#[test]
fn events_of_every_period_and_adaptation_set() {
    let stream = |offset: u64, time: u64, id: &str| {
        format!(
            r#"<EventStream schemeIdUri="urn:x" value="v" timescale="10" presentationTimeOffset="{offset}"><Event presentationTime="{time}" duration="5" id="{id}"/></EventStream>"#
        )
    };
    let dir = DashFixture::build(&DashSpec::new("dash_multiperiod")).dir;
    let path = dir.path().join("manifest.mpd");
    let mpd = std::fs::read_to_string(&path).unwrap();
    // Period 1 (début 12 s) : un flux sur elle, un sur chacun de ses AdaptationSet.
    let p1 = mpd.rfind("<Period").unwrap();
    let (head, tail) = mpd.split_at(p1);
    let open = tail.find('>').unwrap() + 1;
    let set = tail.find("<AdaptationSet").unwrap();
    let in_set = set + tail[set..].find('>').unwrap() + 1;
    let edited = format!(
        "{head}{}{}{}{}{}",
        &tail[..open],
        stream(100, 135, "period"),
        &tail[open..in_set],
        stream(0, 70, "set"),
        &tail[in_set..]
    );
    std::fs::write(&path, edited).unwrap();
    let env = env_at(dir);
    let v = env.indexed(&env.manifest(), 0);
    let got: Vec<_> = events(&*v)
        .into_iter()
        .map(|e| {
            let EventSource::DashEvent { period, stream, .. } = e.source else {
                panic!("{:?}", e.source)
            };
            let table = v.ott().unwrap().table.clone().unwrap();
            let segment = &table.rows(e.segment.unwrap(), 1)[0];
            assert_eq!(segment.dash.map(|d| d.period), Some(period));
            let start = segment.declared_start.unwrap();
            assert!(start <= e.time_s.unwrap());
            assert!(e.time_s.unwrap() < start + segment.declared_duration.unwrap());
            (
                period,
                stream,
                e.id.unwrap(),
                e.time_s,
                e.duration_s,
                e.placed,
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (1, 0, "period".to_owned(), Some(15.5), Some(0.5), true),
            (1, 1, "set".to_owned(), Some(19.0), Some(0.5), true),
        ]
    );
}

/// Hors de la Period (avant, à sa fin, après) ou sans instant calculable : gardé, non placé.
#[covers("DASH.EVENT.01")]
#[test]
fn event_out_of_period_unplaced() {
    let env = with_stream(
        r#"schemeIdUri="urn:x" timescale="1000" presentationTimeOffset="1000""#,
        r#"<Event presentationTime="500" id="before"/><Event presentationTime="1000" id="first"/><Event presentationTime="12999" id="last"/><Event presentationTime="13000" id="end"/><Event presentationTime="60000" id="after"/><Event presentationTime="18446744073709551615" duration="18446744073709551615" id="huge"/>"#,
    );
    let v = env.indexed(&env.manifest(), 0);
    let got: Vec<_> = events(&*v)
        .into_iter()
        .map(|e| (e.id.unwrap(), e.time_s, e.segment, e.placed))
        .collect();
    let row = |id: &str, t: f64, segment: Option<u32>| {
        (id.to_owned(), Some(t), segment, segment.is_some())
    };
    assert_eq!(
        got[..5],
        [
            row("before", -0.5, None),
            row("first", 0.0, Some(0)),
            row("last", 11.999, Some(5)),
            row("end", 12.0, None),
            row("after", 59.0, None),
        ]
    );
    assert_eq!((got[5].2, got[5].3), (None, false));
    assert!(got[5].1.unwrap() > 1e16);

    // `timescale` nul : aucun instant.
    let env = with_stream(
        r#"schemeIdUri="urn:x" timescale="0""#,
        r#"<Event presentationTime="0" duration="1" id="z"/>"#,
    );
    let v = env.indexed(&env.manifest(), 0);
    let ev = events(&*v);
    assert_eq!(ev.len(), 1);
    assert_eq!((ev[0].time_s, ev[0].duration_s), (None, None));
    assert_eq!((ev[0].segment, ev[0].placed), (None, false));
}

/// Les données SCTE-35 sont gardées telles quelles (texte, `@messageData`, XML), coupées à la
/// borne de la base avec leur taille d'origine ; rien n'est décodé.
#[covers("DASH.EVENT.01")]
#[test]
fn scte35_not_decoded() {
    let long = "A".repeat(MAX_EVENT_PAYLOAD + 10);
    let xml = r#"<Signal xmlns="http://www.scte.org/schemas/35/2016"><Binary>/DARAAAAAAAAAP/wAAAAAHpPv/8=</Binary></Signal>"#;
    let env = with_stream(
        &format!(r#"schemeIdUri="{SCTE35_XML}""#),
        &format!(
            r#"<Event presentationTime="1">{xml}</Event><Event presentationTime="2" messageData="/DARAA=="/><Event presentationTime="3">{long}</Event>"#
        ),
    );
    let v = env.indexed(&env.manifest(), 0);
    let ev = events(&*v);
    let data: Vec<_> = ev.iter().map(|e| e.payload.as_slice()).collect();
    assert_eq!(
        data,
        [
            xml.as_bytes(),
            b"/DARAA==".as_slice(),
            &long.as_bytes()[..MAX_EVENT_PAYLOAD]
        ]
    );
    assert_eq!(ev[2].payload_len as usize, long.len());
    // `timescale` absent : 1 (ISO/IEC 23009-1 §5.10.2).
    assert_eq!((ev[0].time_s, ev[0].timescale), (Some(1.0), Some(1)));
    assert!(ev.iter().all(|e| e.scheme.as_deref() == Some(SCTE35_XML)));
    // Aucune piste SCTE-35 ni constat sur la section.
    let msgs = stored(&*v);
    assert!(!msgs.iter().any(|m| m.id.contains("scte35")), "{msgs:#?}");
}

/// Au plus [`MAX_MANIFEST_EVENTS`] événements, et un message situé au 1er écarté.
#[covers("DASH.EVENT.01")]
#[test]
fn events_are_capped_with_a_message() {
    let mut list = String::new();
    for i in 0..MAX_MANIFEST_EVENTS + 2 {
        let _ = write!(list, "\n<Event presentationTime=\"1\" id=\"e{i}\"/>");
    }
    let env = with_stream(r#"schemeIdUri="urn:x""#, &list);
    let v = env.indexed(&env.manifest(), 0);
    assert_eq!(events(&*v).len(), MAX_MANIFEST_EVENTS);
    let found = of_dash(stored(&*v), &["dash-events-capped", "hls-events-capped"]);
    assert_eq!(found.len(), 1, "{found:#?}");
    let m = &found[0];
    assert_eq!(m.id, "dash-events-capped");
    assert_eq!(
        (m.family, m.severity, m.sub_family.as_str()),
        (Family::Dash, Severity::Warning, "Events")
    );
    assert_eq!(uint(m, "max"), Some(MAX_MANIFEST_EVENTS as u64));
    let line = line_of(&env, &format!("id=\"e{MAX_MANIFEST_EVENTS}\""));
    assert_eq!(uint(m, "line"), Some(u64::from(line)));
}

/// Un rendu audio n'a que sa table : ses événements y sont placés aussi.
#[covers("DASH.EVENT.01")]
#[test]
fn audio_representation_has_the_events() {
    let env = edited(Vec::new());
    let v = env.open(&env.manifest(), VariantRef::Rendition(0));
    let ev = events(&*v);
    assert_eq!(ev.len(), 2);
    assert!(ev.iter().all(|e| e.placed && e.segment.is_some()));
}

// ------------------------------------------------------------------ InbandEventStream

/// Cohérence de la Representation analysée, et d'elle seule.
#[covers("DASH.EVENT.02", "SEG.EVENT.03")]
#[test]
fn inband_coherence() {
    // Déclaré et présent : rien, ni avant l'analyse, ni après.
    let env = edited(Vec::new());
    let m = env.manifest();
    let control = env.control(&m, "2026-01-01T00:00:00Z");
    let before = m.finding_messages();
    assert!(
        control
            .iter()
            .chain(&before)
            .all(|x| x.sub_family != "Events")
    );
    assert_eq!(coherence(&*env.indexed(&m, 0)), []);

    // ID3 déclaré, aucun `emsg` ID3.
    let both = format!(r#"{INBAND}<InbandEventStream schemeIdUri="{ID3}"/>"#);
    let env = edited(vec![replace(INBAND, &both)]);
    let v = env.indexed(&env.manifest(), 0);
    let found = coherence(&*v);
    assert_eq!(found.len(), 1, "{found:#?}");
    let u = &found[0];
    assert_eq!(
        (u.id.as_str(), u.family, u.severity, u.sub_family.as_str()),
        ("dash-inband-unused", Family::Dash, Severity::Info, "Events")
    );
    assert_eq!(text(u, "scheme"), Some(ID3));
    assert_eq!(uint(u, "variant"), Some(0));
    assert_eq!(
        uint(u, "line"),
        Some(u64::from(line_of(&env, "InbandEventStream")))
    );
    assert!(
        text(u, "path").is_some_and(|p| p.starts_with("Period[0]/AdaptationSet[0]")),
        "{u:#?}"
    );

    // Rien de déclaré : les deux `emsg` du schéma font un seul message.
    let env = edited(vec![replace(INBAND, "")]);
    let v = env.indexed(&env.manifest(), 0);
    let found = coherence(&*v);
    assert_eq!(found.len(), 1, "{found:#?}");
    let u = &found[0];
    assert_eq!(
        (u.id.as_str(), u.family, u.severity, u.sub_family.as_str()),
        (
            "dash-emsg-undeclared",
            Family::Dash,
            Severity::Warning,
            "Events"
        )
    );
    assert_eq!(
        (text(u, "scheme"), uint(u, "count")),
        (Some(SCTE35_BIN), Some(2))
    );
    // 1er `emsg` : en tête du segment 2 (rang 1).
    assert_eq!((uint(u, "segment"), uint(u, "variant")), (Some(1), Some(0)));
    let table = v.ott().unwrap().table.clone().unwrap();
    assert_eq!(table.locate(u.offset.unwrap()), Some(1));

    // La Representation 1 n'a aucun `emsg` : dit quand elle est analysée, jamais avant.
    let env = edited(Vec::new());
    let m = env.manifest();
    assert_eq!(coherence(&*env.indexed(&m, 0)), []);
    let found = coherence(&*env.indexed(&m, 1));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "dash-inband-unused");
    assert_eq!(uint(&found[0], "variant"), Some(1));
}

/// `InbandEventStream` sans schéma : l'attribut absent est dit, pas un flux sans `emsg`.
#[covers("DASH.EVENT.02")]
#[test]
fn inband_without_scheme_is_not_an_unused_stream() {
    let both = format!("{INBAND}<InbandEventStream value=\"1\"/>");
    let env = edited(vec![replace(INBAND, &both)]);
    let m = env.manifest();
    let said: Vec<_> = m.finding_messages().iter().map(|m| m.id).collect();
    assert!(said.contains(&"dash-missing-attribute"), "{said:?}");
    assert_eq!(coherence(&*env.indexed(&m, 0)), []);
}

/// Déclaré sur la Representation : vaut pour elle.
#[covers("DASH.EVENT.02")]
#[test]
fn inband_declared_on_the_representation() {
    let rep = "bandwidth=\"1000000\" width=\"640\" height=\"360\" sar=\"1:1\">";
    let env = edited(vec![
        replace(INBAND, ""),
        MpdEdit::InsertAfter {
            anchor: rep.to_owned(),
            xml: INBAND.to_owned(),
        },
    ]);
    assert_eq!(coherence(&*env.indexed(&env.manifest(), 0)), []);
}

/// Un segment non lu peut porter l'`emsg` : « déclaré sans emsg » n'est pas jugé ; un schéma non
/// déclaré, lui, est constaté.
#[covers("DASH.EVENT.02")]
#[test]
fn unread_segments_prevent_the_unused_verdict() {
    let mut spec = DashSpec::new("dash_events");
    spec.edits = vec![replace(
        INBAND,
        &format!(r#"<InbandEventStream schemeIdUri="{ID3}"/>"#),
    )];
    spec.removed = vec![("0".to_owned(), 5)];
    let env = env_at(DashFixture::build(&spec).dir);
    let found = coherence(&*env.indexed(&env.manifest(), 0));
    let ids: Vec<_> = found.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["dash-emsg-undeclared"]);
}

/// Schémas sans fin : 1 000 messages, puis un compte des autres.
#[covers("DASH.EVENT.02")]
#[test]
fn undeclared_schemes_are_capped() {
    let max = ma_dash::MAX_FINDINGS_PER_MESSAGE;
    let mut spec = DashSpec::new("dash_events");
    let extra = u32::try_from(max + 5).unwrap();
    spec.emsg = (0..extra)
        .map(|i| {
            let e = emsg(&format!("urn:demo:{i}"), i, b"x");
            (("0".to_owned(), 1 + u64::from(i % 6)), e)
        })
        .collect();
    let env = env_at(DashFixture::build(&spec).dir);
    let found = coherence(&*env.indexed(&env.manifest(), 0));
    let undeclared = found.iter().filter(|m| m.id == "dash-emsg-undeclared");
    assert_eq!(undeclared.count(), max);
    let capped: Vec<_> = found
        .iter()
        .filter(|m| m.id == "dash-findings-capped")
        .collect();
    assert_eq!(capped.len(), 1);
    assert_eq!(text(capped[0], "message"), Some("dash-emsg-undeclared"));
    assert_eq!(uint(capped[0], "omitted"), Some(5));
}

/// Analyse annulée : aucun verdict « déclaré sans emsg » sur ce qui n'a pas été lu.
#[covers("DASH.EVENT.02")]
#[test]
fn a_cancelled_pass_does_not_judge_unused() {
    let env = edited(vec![replace(
        INBAND,
        &format!(r#"<InbandEventStream schemeIdUri="{ID3}"/>"#),
    )]);
    let m = env.manifest();
    // Segment 5 retenu : la passe ne peut pas finir.
    let held = "/seg-0-5.m4s";
    env.server.fault(held, Fault::OnGet(Box::new(Fault::Hold)));
    let v = env.open(&m, VariantRef::Variant(0));
    let t0 = Instant::now();
    let asked = || {
        env.server
            .requests()
            .iter()
            .any(|r| r.0 == "GET" && r.1 == held)
    };
    while !asked() {
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "segment 5 jamais lu"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    env.cancel.store(true, Ordering::SeqCst);
    assert!(wait_end(&*v).is_err());
    let found = coherence(&*v);
    assert!(
        !found.iter().any(|x| x.id == "dash-inband-unused"),
        "{found:#?}"
    );
}

/// Deux `emsg` de même schéma, valeur et identifiant aux données différentes, dans une
/// Representation DASH : le contrôle MP4 les confronte d'un segment à l'autre.
#[covers("MP4.CHECK.07")]
#[test]
fn emsg_conflict_across_dash_segments() {
    let mut spec = DashSpec::new("dash_events");
    spec.emsg = vec![
        (("0".to_owned(), 1), emsg(SCTE35_BIN, 77, b"un")),
        (("0".to_owned(), 5), emsg(SCTE35_BIN, 77, b"deux")),
    ];
    let env = env_at(DashFixture::build(&spec).dir);
    let v = env.indexed(&env.manifest(), 0);
    let msgs = stored(&*v);
    let found: Vec<_> = msgs
        .iter()
        .filter(|m| m.id == "mp4-emsg-conflict")
        .collect();
    assert_eq!(found.len(), 1, "{msgs:#?}");
    assert_eq!(coherence(&*v), []);
}

/// Representation TS : ses `emsg` ne sont pas lus. Un flux déclaré est dit non contrôlé, une fois ;
/// sans déclaration, rien.
#[covers("DASH.EVENT.02")]
#[test]
fn inband_in_ts_is_said_unchecked() {
    let unchecked = |edits: Vec<MpdEdit>| {
        let mut spec = DashSpec::new("dash_ts");
        spec.edits = edits;
        let env = env_at(DashFixture::build(&spec).dir);
        let v = env.indexed(&env.manifest(), 0);
        assert_eq!(coherence(&*v), []);
        of_dash(stored(&*v), &["dash-inband-not-checked"])
    };
    assert_eq!(unchecked(Vec::new()), []);
    let declared = |anchor: &str| MpdEdit::InsertAfter {
        anchor: anchor.to_owned(),
        xml: format!(r#"{INBAND}<InbandEventStream schemeIdUri="{ID3}"/>"#),
    };
    let set = declared(r#"startWithSAP="1">"#);
    let rep = MpdEdit::Replace {
        from: r#"width="640" height="360" />"#.to_owned(),
        to: format!(r#"width="640" height="360">{INBAND}</Representation>"#),
    };
    for edit in [set, rep] {
        let found = unchecked(vec![edit]);
        assert_eq!(found.len(), 1, "{found:#?}");
        let m = &found[0];
        assert_eq!(
            (m.family, m.severity, m.sub_family.as_str()),
            (Family::Dash, Severity::Info, "Events")
        );
        assert_eq!(uint(m, "variant"), Some(0));
        assert!(text(m, "path").is_some_and(|p| p.starts_with("Period[0]/AdaptationSet[0]")));
    }
    // Déclaré sur l'autre Representation : ne concerne pas celle-ci.
    let other = MpdEdit::Replace {
        from: r#"width="320" height="180" />"#.to_owned(),
        to: format!(r#"width="320" height="180">{INBAND}</Representation>"#),
    };
    assert_eq!(unchecked(vec![other]), []);
}

/// Indexation en cours : l'image d'un événement est la bonne ou aucune, jamais la dernière connue
/// à sa place.
#[covers("DASH.EVENT.01")]
#[test]
fn event_frame_waits_for_its_picture() {
    let env = edited(Vec::new());
    // L'image 200 est dans ce segment.
    let held = "/seg-0-5.m4s";
    env.server.fault(held, Fault::OnGet(Box::new(Fault::Hold)));
    let v = env.open(&env.manifest(), VariantRef::Variant(0));
    let ev = events(&*v);
    let pres = |e: &EventRow| {
        let video = v.videos().first()?.id;
        let d = dash_event_frame(&*v, video, e).unwrap()?;
        Some(v.frame_info(video, d).unwrap()?.entry.pres_idx)
    };
    let t0 = Instant::now();
    let asked = || {
        env.server
            .requests()
            .iter()
            .any(|r| r.0 == "GET" && r.1 == held)
    };
    while !asked() {
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "segment 5 jamais lu"
        );
        assert_eq!(pres(&ev[1]), None);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(pres(&ev[1]), None);
    env.server.clear_faults(held);
    while !v.progress().complete {
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "indexation sans fin"
        );
        assert!(matches!(pres(&ev[0]), None | Some(75)));
        assert!(matches!(pres(&ev[1]), None | Some(200)));
    }
    wait_end(&*v).unwrap();
    v.store().flush().unwrap();
    assert_eq!((pres(&ev[0]), pres(&ev[1])), (Some(75), Some(200)));
}
