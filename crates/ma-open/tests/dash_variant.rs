//! Representations DASH lues comme une ressource virtuelle (Tâche 8 de M8d) contre le serveur de
//! test local : adressages du corpus, Period mises bout à bout, segments absents, fautifs ou
//! refusés, fichier unique d'un serveur sans `Range`. Aucune requête ne sort de la machine.

// Rangs et tailles de tests bornés par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::assert_is_empty
)]

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_core::{Codec, Family, Message, Param, RapKind, Severity, Unit};
use ma_dash::RepRef;
use ma_io::{IoError, NetErrorKind};
use ma_net::{HttpClient, HttpConfig, MAX_UNRANGED_BYTES};
use ma_open::ott::{
    Container, DashIndexes, DashModel, DashSeg, Discovery, MatchRule, NetResolver, OttManifest,
    Reconstructed, SegmentOrigin, SegmentPlan, SegmentRow, SegmentState, VariantRef,
    open_dash_manifest, open_manifest, representation_chain,
};
use ma_open::{
    BmffKind, EMSG_TRACK, FormatKind, FsResolver, Launch, Location, MediaFile, OpenError,
    OpenOptions, Registry, Resolver, VariantInput,
};
use ma_store::{
    EventRow, MessageFilter, PageFrom, ReadLane, StoreOptions, StoredMessage, Workspace,
};
use ma_testkit::bmff::{
    EmsgSpec, SidxLeaf, emsg_box, find_boxes, insert_top, set_track_id, shift_tfdt, sidx_tree,
    top_level,
};
use ma_testkit::bmff_edit::{BoxEdit, BoxSel, apply, box_range, encrypt_entry};
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::http::{Fault, TestServer};
use ma_testkit::{corpus_file, manifest};
use ma_tr101290::AnalysisOptions;
use ma_trace::covers;
use url::Url;

const SEGMENTS: usize = 6;
const PER_SEGMENT: usize = 50;

struct Env {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    server: TestServer,
    dir: tempfile::TempDir,
    ws: Arc<Workspace>,
    cancel: Arc<AtomicBool>,
    resolver: Arc<dyn Resolver>,
    registry: Registry,
    indexes: Arc<DashIndexes>,
}

fn env_at(dir: tempfile::TempDir) -> Env {
    let server = TestServer::start(dir.path().to_path_buf());
    let cancel = Arc::new(AtomicBool::new(false));
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        Arc::new(HttpClient::new(HttpConfig::default()).unwrap()),
        Arc::clone(&cancel),
        Arc::new(FsResolver),
    ));
    Env {
        server,
        dir,
        ws: Arc::new(Workspace::temporary().unwrap()),
        cancel,
        resolver,
        registry: Registry::mvp_opts(OpenOptions {
            analysis: AnalysisOptions {
                tr: Launch::WithIndex,
                ..AnalysisOptions::default()
            },
            ..OpenOptions::default()
        }),
        indexes: Arc::default(),
    }
}

/// Fixture de `spec` servie en HTTP (MPD : `/manifest.mpd`).
fn env(spec: &DashSpec) -> Env {
    env_at(DashFixture::build(spec).dir)
}

fn corpus(name: &str) -> Env {
    env(&DashSpec::new(name))
}

fn edited(name: &str, edits: &[(&str, &str)]) -> Env {
    let mut s = DashSpec::new(name);
    s.edits = edits
        .iter()
        .map(|(from, to)| MpdEdit::Replace {
            from: (*from).to_owned(),
            to: (*to).to_owned(),
        })
        .collect();
    env(&s)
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

    fn input(&self) -> VariantInput {
        VariantInput {
            resolver: Arc::clone(&self.resolver),
            cache: self.ws.create_seg_cache().unwrap(),
            cancel: Arc::clone(&self.cancel),
            workspace: Arc::clone(&self.ws),
            reconstructed: None,
            dash_indexes: Some(Arc::clone(&self.indexes)),
        }
    }

    fn try_open(
        &self,
        m: &Arc<OttManifest>,
        which: VariantRef,
        input: VariantInput,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        let store = self.ws.create_store(StoreOptions::default()).unwrap();
        self.registry.open_variant(m, which, input, store)
    }

    /// Variante `n` indexée jusqu'au bout.
    fn indexed(&self, n: u32) -> Box<dyn MediaFile> {
        let m = self
            .try_open(&self.manifest(), VariantRef::Variant(n), self.input())
            .unwrap();
        wait_end(&*m).unwrap();
        m
    }

    fn path(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }

    /// Plages demandées par `GET` sur `path`.
    fn gets(&self, path: &str) -> Vec<Option<String>> {
        self.server
            .requests()
            .into_iter()
            .filter(|(m, p, _)| m == "GET" && p == path)
            .map(|(_, _, r)| r)
            .collect()
    }
}

/// Fin de l'indexation (au plus 60 s).
fn wait_end(m: &dyn MediaFile) -> Result<(), OpenError> {
    let t0 = Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            return end;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "indexation sans fin"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn video(m: &dyn MediaFile) -> u32 {
    m.videos().first().expect("une vidéo").id
}

fn frames(m: &dyn MediaFile) -> u32 {
    m.source(video(m)).map_or(0, |s| s.len())
}

fn rows(m: &dyn MediaFile) -> Vec<SegmentRow> {
    let table = m.ott().unwrap().table.as_ref().expect("table");
    table.rows(0, table.len())
}

fn messages(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
}

fn ids(msgs: &[StoredMessage]) -> Vec<&str> {
    msgs.iter().map(|m| m.id.as_str()).collect()
}

fn count(msgs: &[StoredMessage], id: &str) -> usize {
    msgs.iter().filter(|m| m.id == id).count()
}

fn param<'a>(m: &'a StoredMessage, name: &str) -> Option<&'a Param> {
    m.params.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

/// Images par segment de la table.
fn per_segment(m: &dyn MediaFile) -> Vec<usize> {
    let v = video(m);
    let offsets: Vec<u64> = (0..frames(m))
        .map(|i| m.frame_info(v, i).unwrap().unwrap().offset)
        .collect();
    rows(m)
        .iter()
        .map(|r| offsets.iter().filter(|o| r.virt.contains(o)).count())
        .collect()
}

fn missing(r: &SegmentRow) -> Option<NetErrorKind> {
    match &r.state {
        SegmentState::Missing { kind } => Some(kind.clone()),
        _ => None,
    }
}

/// Aucun défaut de continuité ni segment perdu.
fn assert_continuous(msgs: &[StoredMessage]) {
    let faults = [
        "mp4-tfdt-gap",
        "mp4-mfhd-not-increasing",
        "mp4-cmaf-segment-not-sap",
        "ott-segment-lost",
        "ts-cc-gap",
    ];
    assert!(
        msgs.iter()
            .all(|x| !faults.contains(&x.id.as_str()) && x.severity != Severity::Error),
        "{:?}",
        ids(msgs)
    );
}

// ------------------------------------------------------------------ adressages

#[covers("DASH.SEG.06", "DASH.VAR.01", "MP4.HLS.01", "SEG.CONT.01")]
#[test]
fn virtual_resource_per_addressing() {
    for name in [
        "dash_template_number",
        "dash_template_time",
        "dash_list",
        "dash_single_file",
    ] {
        let env = corpus(name);
        let m = env.indexed(0);
        assert!(
            matches!(m.format(), FormatKind::Bmff(BmffKind::Fragmented)),
            "{name} : {:?}",
            m.format()
        );
        let table = Arc::clone(m.ott().unwrap().table.as_ref().unwrap());
        let rows = rows(&*m);
        assert_eq!(rows.len(), SEGMENTS, "{name}");
        // Init puis segments, sans trou.
        let inits = table.inits();
        assert_eq!(inits.len(), 1, "{name}");
        assert_eq!(inits[0].virt.start, 0);
        let mut at = inits[0].virt.end;
        for (i, r) in rows.iter().enumerate() {
            assert_eq!(r.virt.start, at, "{name} : segment {i}");
            assert!(!r.virt.is_empty());
            at = r.virt.end;
            assert_eq!(r.seq, i as u64, "Period 0 : clé = rang");
            assert_eq!(r.init, Some(0));
            let start = r.declared_start.unwrap();
            assert!((start - 2.0 * i as f64).abs() < 1e-3, "{name} : {start}");
            assert!(!r.marks.period_change && !r.marks.discontinuity);
            let d = r.dash.expect("place dans le MPD");
            assert_eq!(d.period, 0);
            match name {
                "dash_template_number" => {
                    assert_eq!(r.origin, SegmentOrigin::Computed);
                    assert_eq!(d.number, Some(i as u64 + 1));
                }
                "dash_template_time" => {
                    assert_eq!(r.origin, SegmentOrigin::Computed);
                    assert!(d.time.is_some());
                }
                _ => assert!(
                    matches!(r.origin, SegmentOrigin::Listed { line } if line > 0),
                    "{name} : {:?}",
                    r.origin
                ),
            }
        }
        assert_eq!(at, table.total_len());
        assert_eq!(frames(&*m), manifest(name).frames, "{name}");
        assert_eq!(per_segment(&*m), vec![PER_SEGMENT; SEGMENTS], "{name}");
        assert_continuous(&messages(&*m));
        m.close();
    }
}

/// Lignes d'origine d'une `SegmentList` : celle de chaque `SegmentURL` ; d'un `sidx` : celle du
/// `SegmentBase`.
#[covers("DASH.SEG.06")]
#[test]
fn listed_lines() {
    for (name, tag, step) in [
        ("dash_list", "<SegmentURL", true),
        ("dash_single_file", "<SegmentBase", false),
    ] {
        let env = corpus(name);
        let text = std::fs::read_to_string(env.path("manifest.mpd")).unwrap();
        let first = text.lines().position(|l| l.contains(tag)).unwrap() as u32 + 1;
        let m = env.indexed(0);
        for (i, r) in rows(&*m).iter().enumerate() {
            let line = first + if step { i as u32 } else { 0 };
            assert_eq!(r.origin, SegmentOrigin::Listed { line }, "{name}");
        }
        m.close();
    }
}

#[covers("DASH.SEG.03")]
#[test]
fn media_range_read_by_range() {
    // `mediaRange` de 1000 octets, bornes incluses.
    let env = edited(
        "dash_list",
        &[(
            r#"<SegmentURL media="seg-0-2.m4s" />"#,
            r#"<SegmentURL media="seg-0-2.m4s" mediaRange="1000-1999" />"#,
        )],
    );
    let m = env.indexed(0);
    let r = &rows(&*m)[1];
    assert_eq!(r.virt.end - r.virt.start, 1000);
    assert_eq!(r.source_range, Some(1000..2000));
    let gets = env.gets("/seg-0-2.m4s");
    assert!(!gets.is_empty());
    assert!(
        gets.iter().all(|r| r.as_deref() == Some("bytes=1000-1999")),
        "{gets:?}"
    );
    m.close();
}

// ------------------------------------------------------------------ segments absents, continuité

#[covers("DASH.SEG.06", "SEG.MISSING.01")]
#[test]
fn missing_segment_keeps_row() {
    let env = corpus("dash_faults");
    let m = env.indexed(0);
    let rows = rows(&*m);
    assert_eq!(rows.len(), SEGMENTS);
    assert_eq!(missing(&rows[2]), Some(NetErrorKind::Status(404)));
    assert!(rows[3].marks.after_missing);
    assert_eq!(
        per_segment(&*m),
        [50, 50, 0, 50, 50, 50],
        "le reste s'indexe"
    );
    let msgs = messages(&*m);
    let lost: Vec<_> = msgs.iter().filter(|x| x.id == "ott-segment-lost").collect();
    assert_eq!(lost.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(lost[0].family, Family::Dash, "famille du manifeste (R6)");
    assert_eq!(param(lost[0], "segment"), Some(&Param::UInt(2)));
    m.close();
}

/// Segments TS : la jonction du segment absent n'ajoute ni image perdue ni message, sa ligne dit déjà ce
/// qui manque ; absent dès l'ouverture, ou perdu à la lecture.
#[covers("DASH.SEG.06", "DASH.VAR.02", "SEG.MISSING.01", "LOST.PIC.03")]
#[test]
fn missing_ts_segment_adds_no_picture() {
    let whole = corpus("dash_ts");
    let m = whole.indexed(0);
    let (all, uri) = (per_segment(&*m), rows(&*m)[2].uri.clone());
    m.close();
    for on_get in [false, true] {
        let env = corpus("dash_ts");
        let fault = if on_get {
            Fault::OnGet(Box::new(Fault::NotFound))
        } else {
            Fault::NotFound
        };
        let path = uri[uri.find("/v0/").unwrap_or(0)..].to_owned();
        env.server.fault(&path, fault);
        let m = env.indexed(0);
        assert!(missing(&rows(&*m)[2]).is_some(), "{path}");
        let mut left = all.clone();
        left[2] = 0;
        assert_eq!(per_segment(&*m), left, "{on_get}");
        assert_eq!(frames(&*m) as usize, left.iter().sum::<usize>(), "{on_get}");
        let msgs = messages(&*m);
        assert_eq!(count(&msgs, "ott-segment-lost"), 1);
        let pictures = msgs.iter().filter(|x| x.id.starts_with("ts-picture"));
        assert_eq!(pictures.count(), 0, "{:?}", ids(&msgs));
        m.close();
    }
}

#[covers("DASH.VAR.01", "SEG.CONT.01")]
#[test]
fn tfdt_jump_cites_segment() {
    let mut spec = DashSpec::new("dash_template_number");
    // Segments de numéro 6 (rang 5) : une seconde après la fin du précédent.
    spec.tfdt_shift.push((("0".to_owned(), 6), 12_800));
    let env = env(&spec);
    let m = env.indexed(0);
    let msgs = messages(&*m);
    let gaps: Vec<_> = msgs.iter().filter(|x| x.id == "mp4-tfdt-gap").collect();
    assert_eq!(gaps.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(param(gaps[0], "segment"), Some(&Param::UInt(5)));
    assert!(rows(&*m)[5].virt.contains(&gaps[0].offset.unwrap()));
    m.close();
}

/// `SegmentURL@media` qui ne se joint pas (Ruling 17) : ligne `Missing`, constat situé au
/// manifeste, le reste s'analyse.
#[covers("DASH.SEG.03", "SEG.MISSING.01")]
#[test]
fn faulty_segment_url_is_a_missing_row() {
    let env = edited("dash_list", &[("seg-0-3.m4s", "http://[bad/")]);
    let mf = env.manifest();
    assert_eq!(mf.variants[0].error, None, "la variante reste ouvrable");
    let found: Vec<_> = mf
        .finding_messages()
        .into_iter()
        .filter(|x| x.id == "dash-malformed-attribute")
        .collect();
    assert_eq!(found.len(), 1);
    let m = env.indexed(0);
    let rows = rows(&*m);
    assert_eq!(rows.len(), SEGMENTS);
    assert_eq!(missing(&rows[2]), Some(NetErrorKind::Protocol));
    assert_eq!(per_segment(&*m), [50, 50, 0, 50, 50, 50]);
    m.close();
}

/// Plage déclarée mais inutilisable : l'entrée manque, jamais la ressource entière à sa place.
#[covers("DASH.SEG.03", "SEG.MISSING.01")]
#[test]
fn faulty_media_range_is_a_missing_row() {
    for range in ["abc", "2000-1999", "5-18446744073709551615"] {
        let env = edited(
            "dash_list",
            &[(
                r#"media="seg-0-3.m4s""#,
                &format!(r#"media="seg-0-3.m4s" mediaRange="{range}""#),
            )],
        );
        let mf = env.manifest();
        assert_eq!(mf.variants[0].error, None);
        assert_eq!(
            mf.finding_messages()
                .iter()
                .filter(|x| x.id == "dash-malformed-attribute")
                .count(),
            1,
            "{range}"
        );
        let m = env.indexed(0);
        assert_eq!(missing(&rows(&*m)[2]), Some(NetErrorKind::Protocol));
        assert_eq!(per_segment(&*m), [50, 50, 0, 50, 50, 50], "{range}");
        assert_eq!(env.gets("/seg-0-3.m4s").len(), 0);
        m.close();
    }
}

/// Plage d'init inutilisable : la variante est en erreur, sa table dit chaque segment absent
/// (illisible sans init), et ni l'init ni les segments ne sont lus entiers à la place.
#[covers("DASH.SEG.03", "DASH.SEG.04", "SEG.MISSING.01")]
#[test]
fn faulty_init_range_never_reads_the_whole_file() {
    for (name, from, to, file) in [
        (
            "dash_list",
            r#"sourceURL="init-0.m4s""#,
            r#"sourceURL="init-0.m4s" range="800-1""#,
            "/init-0.m4s",
        ),
        (
            "dash_single_file",
            r#"range="0-800""#,
            r#"range="0-18446744073709551615""#,
            "/manifest-stream0.mp4",
        ),
    ] {
        let env = edited(name, &[(from, to)]);
        let mf = env.manifest();
        assert_eq!(mf.variants[0].error, Some(NetErrorKind::Protocol), "{name}");
        let found = mf.finding_messages();
        assert!(found.iter().any(|x| x.id == "dash-malformed-attribute"));
        let m = env.indexed(0);
        let rows = rows(&*m);
        assert_eq!(rows.len(), SEGMENTS, "{name}");
        assert!(
            rows.iter()
                .all(|r| missing(r) == Some(NetErrorKind::Protocol)),
            "{name}"
        );
        assert!(m.videos().is_empty());
        assert!(env.gets(file).iter().all(Option::is_some), "{name}");
        m.close();
    }
}

/// `Initialization` sans URL ni plage d'un `SegmentBase` : ce qui précède l'index, pas tout le
/// fichier.
#[covers("DASH.SEG.04")]
#[test]
fn bare_initialization_precedes_the_index() {
    let env = edited(
        "dash_single_file",
        &[(r#"<Initialization range="0-800" />"#, "<Initialization/>")],
    );
    let m = env.indexed(0);
    let table = Arc::clone(m.ott().unwrap().table.as_ref().unwrap());
    assert_eq!(table.inits()[0].virt, 0..801);
    assert_eq!(per_segment(&*m), vec![PER_SEGMENT; SEGMENTS]);
    m.close();
}

#[covers("DASH.PARSE.05")]
#[test]
fn remote_file_url_refused() {
    let env = edited("dash_list", &[("seg-0-3.m4s", "file:///etc/hostname")]);
    let m = env.indexed(0);
    let rows = rows(&*m);
    assert_eq!(missing(&rows[2]), Some(NetErrorKind::Refused));
    assert_eq!(per_segment(&*m), [50, 50, 0, 50, 50, 50]);
    m.close();
    // Avec une plage : refusé aussi, dès l'ouverture.
    let env = edited(
        "dash_list",
        &[(
            r#"media="seg-0-3.m4s""#,
            r#"media="file:///etc/hostname" mediaRange="0-3""#,
        )],
    );
    let m = env.indexed(0);
    let r = &self::rows(&*m)[2];
    assert_eq!(missing(r), Some(NetErrorKind::Refused));
    assert!(r.virt.is_empty());
    m.close();
    // Toute la Representation : la table entière, chaque segment refusé, rien d'ouvert.
    let env = edited(
        "dash_template_number",
        &[(
            r#"<Period id="0" start="PT0.0S">"#,
            r#"<BaseURL>file:///etc/</BaseURL><Period id="0" start="PT0.0S">"#,
        )],
    );
    let m = env.indexed(0);
    let rows = self::rows(&*m);
    assert_eq!(rows.len(), SEGMENTS);
    assert!(
        rows.iter()
            .all(|r| missing(r) == Some(NetErrorKind::Refused))
    );
    assert!(m.videos().is_empty());
    assert_eq!(count(&messages(&*m), "ott-segment-lost"), SEGMENTS);
    m.close();
}

// ------------------------------------------------------------------ plusieurs Period

fn emsg_at_1s(id: u32) -> EmsgSpec {
    EmsgSpec {
        version: 1,
        scheme: "urn:test:period".into(),
        value: String::new(),
        timescale: 1000,
        time: 1000,
        duration: 0,
        id,
        data: vec![u8::try_from(id).unwrap()],
        before_fragment: 0,
    }
}

/// Événements `emsg` de l'image `pres_idx` (unités de son alignement).
fn frame_events(m: &dyn MediaFile, pres_idx: u32) -> Vec<EventRow> {
    let a = m.alignment(video(m), pres_idx).unwrap();
    let units: Vec<Unit> = a.tracks.iter().flat_map(|t| t.units.clone()).collect();
    let seqs: Vec<u64> = units
        .iter()
        .filter(|u| u.pid == EMSG_TRACK)
        .map(|u| u.seq)
        .collect();
    m.store()
        .events_of_units(ReadLane::Query, &seqs, 100)
        .unwrap()
}

/// `dash_multiperiod` dont la vidéo de la Period 1 est en H.264 comme celle de la Period 0 :
/// `<prefix>init.m4s` et `<prefix><n>.m4s`, n de 1 à 5.
fn same_codec_periods(prefix: &str) -> Env {
    edited(
        "dash_multiperiod",
        &[
            (r#"codecs="hvc1""#, r#"codecs="avc1.64001e""#),
            ("p1/init-0.m4s", &format!("{prefix}init.m4s")),
            ("p1/seg-0-$Number$.m4s", &format!("{prefix}$Number$.m4s")),
        ],
    )
}

#[covers("DASH.PERIOD.01", "SEG.DISC.01", "SEG.CONT.01")]
#[test]
fn multiperiod_end_to_end() {
    // Un `emsg` à 1 s (instant brut) dans la 1re seconde de chaque Period : leurs horloges
    // partent toutes deux de 0. Period 1 : copie H.264 des 5 premiers segments.
    let env = same_codec_periods("p1/h-");
    let src = corpus_file("dash_multiperiod");
    let src = src.parent().unwrap();
    for k in 1..=5 {
        std::fs::copy(
            src.join(format!("seg-0-{k}.m4s")),
            env.path(&format!("p1/h-{k}.m4s")),
        )
        .unwrap();
    }
    for (path, id) in [("seg-0-1.m4s", 0), ("p1/h-1.m4s", 1)] {
        let mut seg = std::fs::read(env.path(path)).unwrap();
        let styp = top_level(&seg)[0];
        assert_eq!(styp.1, *b"styp");
        insert_top(&mut seg, styp.0 + styp.2, &emsg_box(&emsg_at_1s(id)));
        std::fs::write(env.path(path), seg).unwrap();
    }
    // Init de la Period 1 retouché : dimensions déclarées fausses (R13).
    let bytes = apply(
        &std::fs::read(src.join("init-0.m4s")).unwrap(),
        &[BoxEdit::Set {
            at: BoxSel::parse("moov/trak/mdia/minf/stbl/stsd/avc1").unwrap(),
            field: "width".into(),
            value: 640 + 16,
        }],
    )
    .unwrap();
    std::fs::write(env.path("p1/h-init.m4s"), bytes).unwrap();

    let m = env.indexed(0);
    let rows = rows(&*m);
    assert_eq!(rows.len(), 11);
    assert_eq!(frames(&*m), 300 + 250);
    assert_eq!(per_segment(&*m), vec![PER_SEGMENT; 11]);
    let table = Arc::clone(m.ott().unwrap().table.as_ref().unwrap());
    assert_eq!(table.inits().len(), 2);
    for (i, r) in rows.iter().enumerate() {
        let (period, rank) = if i < 6 { (0, i) } else { (1, i - 6) };
        assert_eq!(r.dash.unwrap().period, period);
        assert_eq!(r.seq, (u64::from(period) << 32) | rank as u64);
        assert_eq!(r.init, Some(period));
        assert_eq!(r.marks.period_change, i == 6, "segment {i}");
        assert_eq!(r.marks.init_change, i == 6, "segment {i}");
        let start = r.declared_start.unwrap();
        assert!(
            (start - 2.0 * i as f64).abs() < 1e-3,
            "segment {i} : {start}"
        );
    }
    let msgs = messages(&*m);
    for id in [
        "mp4-tfdt-gap",
        "mp4-mfhd-not-increasing",
        "ott-segment-lost",
        "dash-period-no-match",
    ] {
        assert_eq!(count(&msgs, id), 0, "{:?}", ids(&msgs));
    }
    // Contrôles déclarés relancés sur l'init de la Period 1 : ils citent un de ses segments.
    let decl: Vec<_> = msgs
        .iter()
        .filter(|x| x.id.starts_with("mp4-decl-"))
        .collect();
    assert!(!decl.is_empty(), "{:?}", ids(&msgs));
    for d in &decl {
        assert_eq!(d.id, "mp4-decl-dims");
        let at = d.offset.expect("situé");
        let k = table
            .locate(at)
            .map(|k| rows[k as usize].dash.unwrap().period);
        assert_eq!(k, Some(1), "octet {at}");
        assert!(
            matches!(param(d, "segment"), Some(Param::UInt(k)) if *k >= 6),
            "{:?}",
            d.params
        );
    }

    // Instants bruts recouvrants : même PTS dans les deux Period, chacun dans la sienne.
    let v = video(&*m);
    let mut seen = [0usize; 2];
    for d in 0..frames(&*m) {
        let info = m.frame_info(v, d).unwrap().unwrap();
        let k = table.locate(info.offset).unwrap() as usize;
        let period = rows[k].dash.unwrap().period;
        for e in frame_events(&*m, info.entry.pres_idx) {
            seen[period as usize] += 1;
            assert_eq!(e.id, Some(period.to_string()), "image {d}");
        }
    }
    assert_eq!(seen, [1, 1], "chaque emsg rendu une fois, dans sa Period");
    m.close();
}

/// Period 1 aux mêmes URL que la Period 0 (contenu répété) : un init par Period tout de même,
/// donc une discontinuité à la jonction, et l'horloge qui repart n'est pas un défaut.
#[covers("DASH.PERIOD.01", "SEG.DISC.01")]
#[test]
fn repeated_period_urls_still_change_init() {
    let env = same_codec_periods("seg-0-");
    std::fs::copy(env.path("init-0.m4s"), env.path("seg-0-init.m4s")).unwrap();
    let mpd = std::fs::read_to_string(env.path("manifest.mpd")).unwrap();
    std::fs::write(
        env.path("manifest.mpd"),
        mpd.replace("seg-0-init.m4s", "init-0.m4s"),
    )
    .unwrap();
    let m = env.indexed(0);
    let rows = rows(&*m);
    let table = Arc::clone(m.ott().unwrap().table.as_ref().unwrap());
    let inits = table.inits();
    assert_eq!(inits.len(), 2);
    assert_eq!(inits[0].uri, inits[1].uri);
    assert!(rows[6].marks.init_change && rows[6].marks.period_change);
    assert!(table.discontinuities().contains(inits[1].virt.start));
    assert_eq!(frames(&*m), 550);
    assert_continuous(&messages(&*m));
    m.close();
}

/// Messages `mp4-init-change-track` de raison `reason`.
fn init_changes<'a>(msgs: &'a [StoredMessage], reason: &str) -> Vec<&'a StoredMessage> {
    msgs.iter()
        .filter(|x| {
            x.id == "mp4-init-change-track"
                && param(x, "reason") == Some(&Param::Text(reason.into()))
        })
        .collect()
}

/// Vidéo de chaque Period de `dash_multiperiod`, fichiers de `env` mis bout à bout (init, puis
/// segments) et ouverts comme un fMP4 local.
fn originals(env: &Env) -> [Box<dyn MediaFile>; 2] {
    [("", 6), ("p1/", 5)].map(|(dir, n)| {
        let mut bytes = std::fs::read(env.path(&format!("{dir}init-0.m4s"))).unwrap();
        for k in 1..=n {
            bytes.extend(std::fs::read(env.path(&format!("{dir}seg-0-{k}.m4s"))).unwrap());
        }
        let path = env.path(&format!("original-{n}.mp4"));
        std::fs::write(&path, bytes).unwrap();
        let m = env
            .registry
            .open(
                Location::File(path),
                Arc::new(FsResolver),
                &env.ws,
                StoreOptions::default(),
            )
            .unwrap();
        wait_end(&*m).unwrap();
        m
    })
}

/// Les 550 images de `dash_multiperiod` : rangs continus, aucune image de la Period 1 avant la
/// jonction, un codec par Period, 50 images par segment, octets de chaque AU égaux à ceux du
/// fichier d'origine converti.
fn assert_two_codecs(env: &Env, m: &dyn MediaFile) {
    assert_eq!(frames(m), 550);
    assert_eq!(per_segment(m), vec![PER_SEGMENT; 11]);
    let src = m.source(video(m)).unwrap();
    assert_eq!(src.codec(), Codec::H264);
    let originals = originals(env);
    let parts = originals.each_ref().map(|o| o.source(video(&**o)).unwrap());
    assert_eq!((parts[0].len(), parts[1].len()), (300, 250));
    let (mut got, mut want) = (Vec::new(), Vec::new());
    for d in 0..550 {
        let (part, base) = if d < 300 { (0, 0) } else { (1, 300) };
        let e = src.entry(d).unwrap();
        let o = parts[part].entry(d - base).unwrap();
        assert_eq!(
            (e.decode_idx, e.pres_idx, e.picture, e.rap, e.leading),
            (d, o.pres_idx + base, o.picture, o.rap, o.leading),
            "image {d}"
        );
        assert_eq!(src.decode_idx_of(e.pres_idx), Some(d));
        let codec = [Codec::H264, Codec::Hevc][part];
        assert_eq!(src.codec_at(d), codec, "image {d}");
        src.read_au(d, &mut got).unwrap();
        parts[part].read_au(d - base, &mut want).unwrap();
        assert!(got == want, "octets de l'AU {d}");
    }
    assert_ne!(src.entry(300).unwrap().rap, RapKind::None);
}

/// Changement de codec à la jonction (`dash_multiperiod` : H.264 puis HEVC) : les images des deux
/// Period sont indexées, chacune dans son codec, et `mp4-init-change-track` (`codec`,
/// information) le dit au segment qui ouvre la Period.
#[covers("DASH.PERIOD.01", "MP4.HLS.01")]
#[test]
fn codec_change_between_periods_is_indexed() {
    let env = corpus("dash_multiperiod");
    let m = env.indexed(0);
    let rows = rows(&*m);
    assert_eq!(rows.len(), 11);
    for (i, r) in rows.iter().enumerate() {
        assert_eq!(r.marks.period_change, i == 6, "segment {i}");
        assert!(missing(r).is_none());
    }
    let msgs = messages(&*m);
    assert_continuous(&msgs);
    assert_eq!(count(&msgs, "mp4-presentation-order"), 0);
    assert_eq!(count(&msgs, "mp4-init-change-track"), 1, "{:?}", ids(&msgs));
    let change = init_changes(&msgs, "codec")[0];
    assert_eq!(change.severity, Severity::Info);
    assert_eq!(param(change, "track"), Some(&Param::UInt(1)));
    assert_eq!(param(change, "segment"), Some(&Param::UInt(6)));
    // Rien n'est comparé entre les deux codecs.
    assert!(
        msgs.iter().all(|x| !x.id.starts_with("mp4-decl-")),
        "{:?}",
        ids(&msgs)
    );
    assert_two_codecs(&env, &*m);
    m.close();
}

/// Renumérote la piste `from` en `to` dans les fichiers `files` de `env`.
fn renumber(env: &Env, files: &[String], from: u32, to: u32) {
    for f in files {
        let mut b = std::fs::read(env.path(f)).unwrap();
        assert!(set_track_id(&mut b, from, to) > 0, "{f}");
        std::fs::write(env.path(f), b).unwrap();
    }
}

/// `track_ID` 1 puis 2 d'une Period à l'autre : seule vidéo de chaque init, c'est la même piste
/// (identifiant public : celui du 1er init) ; même codec, puis codec différent.
#[covers("DASH.PERIOD.01")]
#[test]
fn track_id_change_between_periods() {
    // Même codec : la Period 1 est une copie des 5 premiers segments H.264.
    let env = same_codec_periods("p1/h-");
    for (from, to) in std::iter::once(("init-0.m4s".to_owned(), "p1/h-init.m4s".to_owned()))
        .chain((1..=5).map(|k| (format!("seg-0-{k}.m4s"), format!("p1/h-{k}.m4s"))))
    {
        std::fs::copy(env.path(&from), env.path(&to)).unwrap();
        renumber(&env, &[to], 1, 2);
    }
    let m = env.indexed(0);
    let msgs = messages(&*m);
    assert_continuous(&msgs);
    assert_eq!(count(&msgs, "mp4-init-change-track"), 0, "{:?}", ids(&msgs));
    assert_eq!(video(&*m), 1);
    assert_eq!(per_segment(&*m), vec![PER_SEGMENT; 11]);
    let src = m.source(1).unwrap();
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for d in [0, 1, 249] {
        src.read_au(d, &mut a).unwrap();
        src.read_au(300 + d, &mut b).unwrap();
        assert!(a == b, "image {d}");
        assert_eq!(src.codec_at(300 + d), Codec::H264);
    }
    m.close();

    let env = corpus("dash_multiperiod");
    let files: Vec<String> = std::iter::once("p1/init-0.m4s".to_owned())
        .chain((1..=5).map(|k| format!("p1/seg-0-{k}.m4s")))
        .collect();
    renumber(&env, &files, 1, 2);
    let m = env.indexed(0);
    let msgs = messages(&*m);
    assert_continuous(&msgs);
    assert_eq!(count(&msgs, "mp4-init-change-track"), 1, "{:?}", ids(&msgs));
    assert_eq!(init_changes(&msgs, "codec").len(), 1);
    assert_two_codecs(&env, &*m);
    m.close();
}

/// Drapeau synchrone faux dans une Period dont la piste est renumérotée : le contrôleur
/// déclaré/mesuré suit les `traf` du nouveau `track_ID`, sous l'identifiant public.
#[covers("DASH.PERIOD.01")]
#[test]
fn renumbered_track_is_still_checked() {
    let env = corpus("dash_multiperiod");
    let files: Vec<String> = std::iter::once("p1/init-0.m4s".to_owned())
        .chain((1..=5).map(|k| format!("p1/seg-0-{k}.m4s")))
        .collect();
    let path = env.path("p1/seg-0-2.m4s");
    let mut seg = std::fs::read(&path).unwrap();
    // Drapeaux du 1er échantillon du `trun` (synchrone) remplacés par « non synchrone » : après
    // l'en-tête, le compte et `data_offset`, chaque échantillon a taille, drapeaux et décalage.
    let (trun, _) = find_boxes(&seg, &[*b"moof", *b"traf", *b"trun"])[0];
    let flags = u32::from_be_bytes(seg[trun + 8..trun + 12].try_into().unwrap());
    assert_eq!(flags & 0xFF_FFFF, 0xE01);
    let at = trun + 24;
    seg[at..at + 4].copy_from_slice(&0x0101_0000u32.to_be_bytes());
    std::fs::write(&path, seg).unwrap();
    renumber(&env, &files, 1, 2);
    let m = env.indexed(0);
    let msgs = messages(&*m);
    let found: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "mp4-decl-rap-not-sync")
        .collect();
    assert_eq!(found.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(param(found[0], "track"), Some(&Param::UInt(1)));
    assert_eq!(found[0].decode_idx, Some(350));
    assert_eq!(param(found[0], "segment"), Some(&Param::UInt(7)));
    m.close();
}

/// Vidéo renumérotée de 1 en 2, puis un trou de `tfdt` : le constat de continuité dit la piste 1,
/// comme les contrôles déclarés du même fragment.
#[covers("DASH.PERIOD.01", "MP4.CHECK.05")]
#[test]
fn tfdt_gap_of_a_renumbered_video_cites_the_public_track() {
    let env = corpus("dash_multiperiod");
    let path = env.path("p1/seg-0-3.m4s");
    let mut seg = std::fs::read(&path).unwrap();
    shift_tfdt(&mut seg, 0, 1000);
    std::fs::write(&path, seg).unwrap();
    renumber(&env, &period1_files(), 1, 2);
    let m = env.indexed(0);
    let msgs = messages(&*m);
    let tracks: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "mp4-tfdt-gap")
        .map(|x| (param(x, "track"), param(x, "segment")))
        .collect();
    // Le trou, puis le retour à l'horloge d'origine au segment suivant.
    let track = Some(&Param::UInt(1));
    assert_eq!(
        tracks,
        [
            (track, Some(&Param::UInt(8))),
            (track, Some(&Param::UInt(9)))
        ]
    );
    m.close();
}

/// Init et segments vidéo de la Period 1 de `dash_multiperiod`.
fn period1_files() -> Vec<String> {
    std::iter::once("p1/init-0.m4s".to_owned())
        .chain((1..=5).map(|k| format!("p1/seg-0-{k}.m4s")))
        .collect()
}

/// Entrée vidéo `kind` de l'init `file` de `env` rendue chiffrée.
fn encrypt_init(env: &Env, file: &str, kind: &str) {
    let path = env.path(file);
    let sel = BoxSel::parse(&format!("moov/trak/mdia/minf/stbl/stsd/{kind}")).unwrap();
    let b = encrypt_entry(&std::fs::read(&path).unwrap(), &sel, [7; 16]).unwrap();
    std::fs::write(&path, b).unwrap();
}

/// Les 300 images de la Period 0 en clair, comme dans son fichier d'origine : octets et syntaxe ;
/// aucune image de la Period 1, chiffrée. Le chiffrement et la fin de l'indexation de la piste
/// sont dits, une fois chacun, au segment qui ouvre la Period.
fn assert_clear_part_kept(env: &Env, m: &dyn MediaFile) {
    let msgs = messages(m);
    let v = video(m);
    let src = m.source(v).expect("la partie en clair a une source");
    assert_eq!(src.len(), 300);
    let mut per = vec![PER_SEGMENT; 6];
    per.resize(11, 0);
    assert_eq!(per_segment(m), per);
    m.store().flush().unwrap();
    let syn = m.syntax(v).expect("la partie en clair a sa syntaxe");
    let [origin, _] = originals(env);
    let (o_src, o_syn) = (origin.source(1).unwrap(), origin.syntax(1).unwrap());
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for d in [0, 150, 299] {
        src.read_au(d, &mut a).unwrap();
        o_src.read_au(d, &mut b).unwrap();
        assert!(a == b, "octets de l'AU {d}");
        let (got, want) = (
            syn.frame(d, &|| false).unwrap(),
            o_syn.frame(d, &|| false).unwrap(),
        );
        assert!(got.syntax.interpretable, "image {d}");
        assert_eq!(got.syntax.units, want.syntax.units, "image {d}");
        assert_eq!(
            syn.data(d, &|| false).unwrap().poc,
            o_syn.data(d, &|| false).unwrap().poc
        );
    }
    let change = init_changes(&msgs, "encrypted");
    assert_eq!(change.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(count(&msgs, "mp4-init-change-track"), 1);
    let encrypted: Vec<_> = msgs.iter().filter(|m| m.id == "mp4-encrypted").collect();
    assert_eq!(encrypted.len(), 1);
    assert_eq!(
        param(encrypted[0], "part"),
        Some(&Param::Text("part".to_owned()))
    );
    assert_eq!(change[0].severity, Severity::Warning);
    assert_eq!(param(change[0], "track"), Some(&Param::UInt(1)));
    assert_eq!(param(change[0], "segment"), Some(&Param::UInt(6)));
}

/// H.264 en clair, puis HEVC chiffré.
#[covers("DASH.PERIOD.01", "MP4.ENC.01")]
#[test]
fn clear_period_kept_before_an_encrypted_one_of_another_codec() {
    let env = corpus("dash_multiperiod");
    encrypt_init(&env, "p1/init-0.m4s", "hvc1");
    let m = env.indexed(0);
    assert_clear_part_kept(&env, &*m);
    m.close();
}

/// H.264 en clair, puis H.264 chiffré dans une piste de `track_ID` `to`.
fn assert_clear_h264_kept_before_encrypted_h264(to: u32) {
    let env = same_codec_periods("p1/h-");
    std::fs::copy(env.path("init-0.m4s"), env.path("p1/h-init.m4s")).unwrap();
    encrypt_init(&env, "p1/h-init.m4s", "avc1");
    let mut files = vec!["p1/h-init.m4s".to_owned()];
    for k in 1..=5 {
        files.push(format!("p1/h-{k}.m4s"));
        std::fs::copy(env.path(&format!("seg-0-{k}.m4s")), env.path(&files[k])).unwrap();
    }
    if to != 1 {
        renumber(&env, &files, 1, to);
    }
    let m = env.indexed(0);
    assert_clear_part_kept(&env, &*m);
    m.close();
}

/// Même codec, même `track_ID`, chiffré ensuite.
#[covers("DASH.PERIOD.01", "MP4.ENC.01")]
#[test]
fn clear_period_kept_before_an_encrypted_one_of_the_same_track() {
    assert_clear_h264_kept_before_encrypted_h264(1);
}

/// Même codec, piste renumérotée et chiffrée ensuite.
#[covers("DASH.PERIOD.01", "MP4.ENC.01")]
#[test]
fn clear_period_kept_before_an_encrypted_renumbered_one() {
    assert_clear_h264_kept_before_encrypted_h264(2);
}

/// Nouvel init à deux vidéos, aucune du `track_ID` du film : rien n'est deviné, la vidéo est
/// absente comme avant.
#[covers("DASH.PERIOD.01")]
#[test]
fn two_candidate_videos_not_guessed() {
    let env = corpus("dash_multiperiod");
    let segs: Vec<String> = (1..=5).map(|k| format!("p1/seg-0-{k}.m4s")).collect();
    renumber(&env, &segs, 1, 2);
    let init = env.path("p1/init-0.m4s");
    let sel = |s: &str| BoxSel::parse(s).unwrap();
    let mut b = apply(
        &std::fs::read(&init).unwrap(),
        &[
            BoxEdit::Duplicate {
                at: sel("moov/trak"),
            },
            BoxEdit::Duplicate {
                at: sel("moov/mvex/trex"),
            },
        ],
    )
    .unwrap();
    assert!(set_track_id(&mut b, 1, 3) > 0);
    let b = apply(
        &b,
        &[
            BoxEdit::Set {
                at: sel("moov/trak[0]/tkhd"),
                field: "track_id".into(),
                value: 2,
            },
            BoxEdit::Bytes {
                at: sel("moov/mvex/trex[0]"),
                offset: 4,
                bytes: vec![0, 0, 0, 2],
            },
        ],
    )
    .unwrap();
    std::fs::write(&init, b).unwrap();
    let m = env.indexed(0);
    let msgs = messages(&*m);
    assert_eq!(frames(&*m), 300);
    let absent = init_changes(&msgs, "absent");
    assert_eq!(absent.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(absent[0].severity, Severity::Warning);
    assert_eq!(param(absent[0], "track"), Some(&Param::UInt(1)));
    assert_eq!(param(absent[0], "segment"), Some(&Param::UInt(6)));
    assert_eq!(init_changes(&msgs, "new").len(), 2);
    assert_eq!(init_changes(&msgs, "codec").len(), 0);
    m.close();
}

/// Vidéo de la Period 1 d'un codec que l'analyseur ne lit pas : ses images ne sont pas indexées,
/// et le message ne dit pas le contraire.
#[covers("DASH.PERIOD.01")]
#[test]
fn unsupported_codec_after_change_is_a_warning() {
    let env = corpus("dash_multiperiod");
    let init = env.path("p1/init-0.m4s");
    let mut b = std::fs::read(&init).unwrap();
    let at = b.windows(4).position(|w| w == b"hvc1").unwrap();
    // Boîte `ftyp` : les marques ne contiennent pas `hvc1`, seule l'entrée change.
    b[at..at + 4].copy_from_slice(b"vp09");
    std::fs::write(&init, b).unwrap();
    let m = env.indexed(0);
    let msgs = messages(&*m);
    assert_eq!(frames(&*m), 300);
    let change = init_changes(&msgs, "unsupported");
    assert_eq!(change.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(change[0].severity, Severity::Warning);
    assert_eq!(count(&msgs, "mp4-init-change-track"), 1);
    m.close();
}

/// Jeux H.264 de l'init 0 : PPS 0 recopié sous l'identifiant 5.
fn with_second_pps(init: &[u8]) -> Vec<u8> {
    let sel = BoxSel::parse("moov/trak/mdia/minf/stbl/stsd/avc1/avcC").unwrap();
    let (at, size) = box_range(init, &sel).unwrap();
    let c = &init[at + 8..at + size];
    assert_eq!(c[5] & 0x1F, 1, "un SPS");
    let sps = 8 + usize::from(u16::from_be_bytes([c[6], c[7]]));
    assert_eq!(c[sps], 1, "un PPS");
    let len = usize::from(u16::from_be_bytes([c[sps + 1], c[sps + 2]]));
    let pps = &c[sps + 3..sps + 3 + len];
    // Bits de la charge : `ue(0)` = `1` remplacé par `ue(5)` = `00110`, complétés à l'octet.
    let bit = |k: usize| (pps[1 + k / 8] >> (7 - k % 8)) & 1;
    assert_eq!(bit(0), 1, "PPS 0");
    let mut bits = vec![0, 0, 1, 1, 0];
    bits.extend((1..8 * (pps.len() - 1)).map(bit));
    bits.resize(bits.len().next_multiple_of(8), 0);
    let mut second = vec![pps[0]];
    second.extend(
        bits.chunks(8)
            .map(|b| b.iter().fold(0, |acc, x| acc << 1 | x)),
    );
    let mut body = c[..sps].to_vec();
    body.push(2);
    body.extend_from_slice(&c[sps + 1..sps + 3 + len]);
    body.extend_from_slice(&(second.len() as u16).to_be_bytes());
    body.extend_from_slice(&second);
    body.extend_from_slice(&c[sps + 3 + len..]);
    let mut avcc = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    avcc.extend_from_slice(b"avcC");
    avcc.extend_from_slice(&body);
    let edits = [
        BoxEdit::Insert {
            parent: Some(BoxSel::parse("moov/trak/mdia/minf/stbl/stsd/avc1").unwrap()),
            after: Some(sel.clone()),
            bytes: avcc,
        },
        BoxEdit::Remove { at: sel },
    ];
    apply(init, &edits).unwrap()
}

/// Syntaxe et données de part et d'autre du changement : celles des fichiers d'origine, chaque
/// image dans son codec, jeux actifs de la même partie.
#[covers("DASH.PERIOD.01")]
#[test]
fn syntax_after_codec_change() {
    let env = corpus("dash_multiperiod");
    let init = env.path("init-0.m4s");
    let b = with_second_pps(&std::fs::read(&init).unwrap());
    std::fs::write(&init, b).unwrap();
    let m = env.indexed(0);
    let v = video(&*m);
    let originals = originals(&env);
    let (parts, never) = (
        originals.each_ref().map(|o| o.syntax(video(&**o)).unwrap()),
        || false,
    );
    // Le PPS 5 est en base, et reste le dernier de son identifiant après le changement.
    m.store().flush().unwrap();
    let before = m
        .store()
        .param_sets_for(ReadLane::Query, v, 310)
        .unwrap()
        .before;
    assert!(before.iter().any(|r| r.id == 5 && r.decode_idx == 0));
    let syn = m.syntax(v).unwrap();
    // Aller et retour : ni l'arbre ni le parcours de POC gardé ne passent d'un codec à l'autre.
    for d in [299, 300, 310, 299, 549, 0] {
        let (part, base) = if d < 300 { (0, 0) } else { (1, 300) };
        let codec = [Codec::H264, Codec::Hevc][part];
        assert_eq!(syn.codec_at(d), codec);
        let got = syn.frame(d, &never).unwrap();
        let want = parts[part].frame(d - base, &never).unwrap();
        assert!(got.syntax.interpretable, "image {d}");
        assert_eq!(got.au, want.au, "image {d}");
        assert_eq!(got.syntax.units, want.syntax.units, "image {d}");
        assert_eq!(got.inserted, want.inserted);
        assert_ne!(got.syntax.active.len(), 0);
        assert_eq!(got.syntax.active.len(), want.syntax.active.len());
        for (a, w) in got.syntax.active.iter().zip(&want.syntax.active) {
            assert_eq!((a.kind, a.id, &a.trees), (w.kind, w.id, &w.trees));
            assert!(
                a.decode_idx >= base,
                "image {d} : jeu de l'image {}",
                a.decode_idx
            );
        }
        let got = syn.data(d, &never).unwrap();
        let want = parts[part].data(d - base, &never).unwrap();
        assert!(got.poc.is_some(), "image {d}");
        assert_eq!(
            (got.poc, got.pic, got.seq, got.grids, got.tiles),
            (want.poc, want.pic, want.seq, want.grids, want.tiles),
            "image {d}"
        );
        assert_eq!(
            syn.seq_size(d).unwrap(),
            parts[part].seq_size(d - base).unwrap()
        );
    }
    m.close();
}

/// HEVC sans jeux (configuration vidée, jeux du flux rendus illisibles) après une partie H.264 : aucun jeu H.264 de même genre et
/// identifiant n'est pris pour le jeu actif.
#[covers("DASH.PERIOD.01")]
#[test]
fn sets_of_the_other_codec_are_never_active() {
    let env = corpus("dash_multiperiod");
    let init = env.path("p1/init-0.m4s");
    let b = apply(
        &std::fs::read(&init).unwrap(),
        &[BoxEdit::Bytes {
            at: BoxSel::parse("moov/trak/mdia/minf/stbl/stsd/hvc1/hvcC").unwrap(),
            // `numOfArrays` nul.
            offset: 22,
            bytes: vec![0],
        }],
    )
    .unwrap();
    std::fs::write(&init, b).unwrap();
    for k in 1..=5 {
        let path = env.path(&format!("p1/seg-0-{k}.m4s"));
        let mut seg = std::fs::read(&path).unwrap();
        let (mdat, size) = find_boxes(&seg, &[*b"mdat"])[0];
        let (mut at, mut hidden) = (mdat + 8, 0);
        while at < mdat + size {
            let n = u32::from_be_bytes(seg[at..at + 4].try_into().unwrap()) as usize;
            // VPS, SPS, PPS : type d'unité réservé (41).
            if (32..=34).contains(&((seg[at + 4] >> 1) & 0x3F)) {
                seg[at + 4] = 41 << 1;
                hidden += 1;
            }
            at += 4 + n;
        }
        assert_eq!((at, hidden % 3), (mdat + size, 0));
        assert_ne!(hidden, 0);
        std::fs::write(&path, seg).unwrap();
    }
    let m = env.indexed(0);
    assert_eq!(frames(&*m), 550);
    let syn = m.syntax(video(&*m)).unwrap();
    for d in [300, 310] {
        let f = syn.frame(d, &|| false).unwrap();
        assert!(!f.syntax.interpretable, "image {d}");
        assert_eq!(f.syntax.active, vec![], "image {d}");
        let data = syn.data(d, &|| false).unwrap();
        assert_eq!((data.poc, data.seq), (None, None), "image {d}");
        assert_eq!(syn.seq_size(d).unwrap(), None);
    }
    assert!(syn.frame(299, &|| false).unwrap().syntax.interpretable);
    m.close();
}

/// `moov` d'un autre codec au milieu d'un fMP4 local, horloge continue : une seule période, deux
/// codecs, ordre de présentation continu.
#[covers("DASH.PERIOD.01")]
#[test]
fn codec_change_inside_a_file() {
    let env = corpus("dash_multiperiod");
    let read = |p: &str| std::fs::read(env.path(p)).unwrap();
    let mut bytes = read("init-0.m4s");
    for k in 1..=6 {
        bytes.extend(read(&format!("seg-0-{k}.m4s")));
    }
    let init = read("p1/init-0.m4s");
    let mdhd = BoxSel::parse("moov/trak/mdia/mdhd").unwrap();
    let (at, _) = box_range(&init, &mdhd).unwrap();
    let ts = u32::from_be_bytes(init[at + 20..at + 24].try_into().unwrap());
    bytes.extend(init);
    for k in 1..=5 {
        let mut seg = read(&format!("p1/seg-0-{k}.m4s"));
        shift_tfdt(&mut seg, 0, 12 * i64::from(ts));
        bytes.extend(seg);
    }
    let path = env.path("both.mp4");
    std::fs::write(&path, bytes).unwrap();
    let m = env
        .registry
        .open(
            Location::File(path),
            Arc::new(FsResolver),
            &env.ws,
            StoreOptions::default(),
        )
        .unwrap();
    wait_end(&*m).unwrap();
    let msgs = messages(&*m);
    assert_eq!(
        count(&msgs, "mp4-presentation-order"),
        0,
        "{:?}",
        ids(&msgs)
    );
    assert_eq!(init_changes(&msgs, "codec").len(), 1);
    let src = m.source(video(&*m)).unwrap();
    assert_eq!(src.len(), 550);
    let pts: Vec<i64> = (0..550)
        .map(|p| src.entry(src.decode_idx_of(p).unwrap()).unwrap().pts)
        .collect();
    assert!(pts.is_sorted_by(|a, b| a < b));
    assert_eq!(
        (src.codec_at(299), src.codec_at(300)),
        (Codec::H264, Codec::Hevc)
    );
    m.close();
}

fn model(periods: &str) -> Arc<DashModel> {
    let text = format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" profiles="urn:mpeg:dash:profile:isoff-live:2011" mediaPresentationDuration="PT1H" minBufferTime="PT2S">{periods}</MPD>"#
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.mpd");
    std::fs::write(&path, text).unwrap();
    let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
    let m = open_dash_manifest(&Location::File(path), &resolver, &AtomicBool::new(false)).unwrap();
    Arc::clone(m.dash().unwrap())
}

/// Period `id` de 10 s : `extra`, puis un `AdaptationSet` par (id, type, supplément, débits
/// `id:débit` séparés par des espaces).
fn period(id: &str, extra: &str, sets: &[(&str, &str, &str, &str)]) -> String {
    let mut out = format!(r#"<Period id="{id}" duration="PT10S">{extra}"#);
    for (sid, kind, supp, reps) in sets {
        let _ = write!(
            out,
            r#"<AdaptationSet id="{sid}" contentType="{kind}" mimeType="{kind}/mp4">{supp}<SegmentTemplate media="{id}-$RepresentationID$-$Number$.m4s" initialization="i-$RepresentationID$" duration="2"/>"#
        );
        for r in reps.split(' ') {
            let (rid, bw) = r.split_once(':').unwrap();
            let _ = write!(out, r#"<Representation id="{rid}" bandwidth="{bw}"/>"#);
        }
        out.push_str("</AdaptationSet>");
    }
    out + "</Period>"
}

/// Chaîne de la 1re Representation vidéo : `set/rep` de chaque Period, règle, Period sans suite.
fn chain(m: &DashModel) -> (Vec<(String, MatchRule)>, Option<Param>) {
    let (c, end) = representation_chain(m, m.variant_reps[0]);
    let name = |r: RepRef| {
        format!(
            "{}:{}/{}",
            r.period,
            m.set(r).id.unwrap(),
            m.rep(r).id.as_deref().unwrap()
        )
    };
    let end = end.map(|e| {
        assert_eq!((e.id, e.severity), ("dash-period-no-match", Severity::Info));
        assert_eq!(e.family, Family::Dash);
        e.params
            .iter()
            .find(|(n, _)| *n == "period")
            .unwrap()
            .1
            .clone()
    });
    (
        c.into_iter().map(|(r, rule)| (name(r), rule)).collect(),
        end,
    )
}

const ASSET_A: &str = r#"<AssetIdentifier schemeIdUri="urn:a" value="film"/>"#;
const ASSET_B: &str = r#"<AssetIdentifier schemeIdUri="urn:a" value="pub"/>"#;

fn follows(id: &str) -> String {
    format!(
        r#"<SupplementalProperty schemeIdUri="urn:mpeg:dash:period-continuity:2015" value="{id}"/>"#
    )
}

fn expect(list: &[(&str, MatchRule)]) -> Vec<(String, MatchRule)> {
    list.iter().map(|(n, r)| ((*n).to_owned(), *r)).collect()
}

#[covers("DASH.PERIOD.01")]
#[test]
fn chain_rules() {
    use MatchRule::{ClosestBandwidth, Declared, SameIds};
    // Mêmes `@id`, puis débit le plus proche (autres `@id`), puis aucune vidéo : arrêt.
    let m = model(
        &[
            period("a", "", &[("1", "video", "", "hi:1000 lo:200")]),
            period(
                "b",
                "",
                &[
                    ("2", "video", "", "hi:900"),
                    ("1", "video", "", "lo:1000 hi:300"),
                ],
            ),
            period(
                "c",
                "",
                &[
                    ("7", "audio", "", "x:300"),
                    ("8", "video", "", "y:900 z:310"),
                ],
            ),
            period("d", "", &[("8", "audio", "", "z:310")]),
            period("e", "", &[("8", "video", "", "z:310")]),
        ]
        .concat(),
    );
    assert_eq!(
        chain(&m),
        (
            expect(&[
                ("0:1/hi", SameIds),
                ("1:1/hi", SameIds),
                ("2:8/z", ClosestBandwidth)
            ]),
            Some(Param::UInt(3))
        )
    );
    // `AssetIdentifier` : la suite du film reprend celle d'avant la publicité, avant les `@id`.
    let m = model(
        &[
            period("a", ASSET_A, &[("1", "video", "", "v:1000")]),
            period("b", ASSET_B, &[("5", "video", "", "p:500")]),
            period(
                "c",
                ASSET_A,
                &[
                    ("5", "video", "", "p:500"),
                    ("1", "video", "", "w:400 q:990"),
                ],
            ),
        ]
        .concat(),
    );
    assert_eq!(
        chain(&m).0,
        expect(&[
            ("0:1/v", SameIds),
            ("1:5/p", ClosestBandwidth),
            ("2:1/q", Declared)
        ])
    );
    // `period-continuity` : avant l'`AssetIdentifier` et les `@id`, pour l'`AdaptationSet` de même
    // `@id` que celui suivi dans la Period désignée ; ni Period inconnue, ni autre `@id`.
    let m = model(
        &[
            period("a", ASSET_A, &[("1", "video", "", "v:1000")]),
            period(
                "b",
                ASSET_A,
                &[
                    ("1", "video", &follows("inconnue"), "v:900 w:1000"),
                    ("2", "video", &follows("a"), "v:100 w:1000"),
                ],
            ),
        ]
        .concat(),
    );
    assert_eq!(
        chain(&m),
        (expect(&[("0:1/v", SameIds), ("1:1/v", Declared)]), None),
        "l'AssetIdentifier décide"
    );
}

/// Deux ensembles déclarent la suite d'une Period : chacun celle de son homonyme (`@id`), et une
/// déclaration d'un autre ensemble ne détourne pas la chaîne.
#[covers("DASH.PERIOD.01")]
#[test]
fn continuity_follows_the_same_set() {
    use MatchRule::{Declared, SameIds};
    for (n, want) in [(0, "1:1/x"), (1, "1:2/y")] {
        let m = model(
            &[
                period(
                    "a",
                    "",
                    &[("1", "video", "", "u:1000"), ("2", "video", "", "v:1000")],
                ),
                period(
                    "b",
                    "",
                    &[
                        ("2", "video", &follows("a"), "y:500"),
                        ("1", "video", &follows("a"), "x:10"),
                    ],
                ),
            ]
            .concat(),
        );
        let (c, _) = representation_chain(&m, m.variant_reps[n]);
        let (r, rule) = c[1];
        let got = format!(
            "{}:{}/{}",
            r.period,
            m.set(r).id.unwrap(),
            m.rep(r).id.as_deref().unwrap()
        );
        assert_eq!((got.as_str(), rule), (want, Declared));
    }
    // Seul l'autre ensemble déclare une suite : la règle suivante (mêmes `@id`).
    let m = model(
        &[
            period(
                "a",
                "",
                &[("1", "video", "", "v:1000"), ("2", "video", "", "v:1000")],
            ),
            period(
                "b",
                "",
                &[
                    ("2", "video", &follows("a"), "v:1000"),
                    ("1", "video", "", "v:1000"),
                ],
            ),
        ]
        .concat(),
    );
    assert_eq!(
        chain(&m).0,
        expect(&[("0:1/v", SameIds), ("1:1/v", SameIds)])
    );
}

/// `WebM` : autre conteneur que MP4, jamais sa suite, même au débit le plus proche.
#[covers("DASH.PERIOD.01")]
#[test]
fn webm_never_follows_mp4() {
    let p = |id: &str, reps: &str| {
        format!(
            r#"<Period id="{id}" duration="PT10S"><AdaptationSet contentType="video"><SegmentTemplate media="$Number$" duration="2"/>{reps}</AdaptationSet></Period>"#
        )
    };
    let m = model(&[
        p("a", r#"<Representation id="v" mimeType="video/mp4" bandwidth="1000"/>"#),
        p(
            "b",
            r#"<Representation id="w" mimeType="video/webm" bandwidth="1000"/><Representation id="x" mimeType="video/mp4" bandwidth="10"/>"#,
        ),
        p("c", r#"<Representation id="w" mimeType="video/WebM; codecs=vp9" bandwidth="1000"/>"#),
    ]
    .concat());
    let (c, end) = representation_chain(&m, m.variant_reps[0]);
    let ids: Vec<_> = c
        .iter()
        .map(|(r, _)| m.rep(*r).id.as_deref().unwrap())
        .collect();
    assert_eq!(ids, ["v", "x"]);
    assert!(end.is_some());
}

/// MPEG-2 TS d'après le sous-type de `@mimeType`, paramètres ignorés ; sous-titres d'un MP4 d'après
/// `@codecs`, écrits sur la Representation.
#[covers("DASH.PARSE.01")]
#[test]
fn container_and_kind_from_the_mime_type() {
    let m = model(
        r#"<Period duration="PT10S"><SegmentTemplate media="$Number$" duration="2"/><AdaptationSet><Representation id="v" mimeType="video/mp2t; codecs=avc1" bandwidth="1"/></AdaptationSet><AdaptationSet><Representation id="a" mimeType="audio/MP2T" bandwidth="1"/></AdaptationSet></Period>"#,
    );
    let ts = [m.variant_reps[0], m.rendition_reps[0]].map(|r| m.container(r));
    assert_eq!(ts, [Container::Mp2t; 2]);
    let m = model(
        r#"<Period duration="PT10S"><AdaptationSet mimeType="application/mp4"><SegmentTemplate media="$Number$" duration="2"/><Representation id="t" codecs="stpp.ttml.im1t" bandwidth="1"/></AdaptationSet></Period>"#,
    );
    assert_eq!(m.kind(m.other_reps[0]), ma_dash::ContentKind::Text);
}

/// `dash_single_file` en deux Period du même fichier : la 1re de `first` secondes, la 2e
/// (`presentationTimeOffset` au même instant) jusqu'à la fin.
fn shared_file(first: u32) -> Env {
    shared_file_at(u64::from(first) * 1_000_000)
}

/// [`shared_file`], limite en microsecondes.
fn shared_file_at(us: u64) -> Env {
    let text = std::fs::read_to_string(corpus_file("dash_single_file")).unwrap();
    let (a, b) = (
        text.find("<Period").unwrap(),
        text.find("</Period>").unwrap() + "</Period>".len(),
    );
    let period = &text[a..b];
    let head = r#"id="0" start="PT0.0S""#;
    assert!(period.contains(head));
    let duration = format!("PT{}.{:06}S", us / 1_000_000, us % 1_000_000);
    let p0 = period.replace(head, &format!(r#"id="0" duration="{duration}""#));
    let p1 = period.replace(head, r#"id="1""#).replace(
        "<SegmentBase ",
        &format!(r#"<SegmentBase timescale="1000000" presentationTimeOffset="{us}" "#),
    );
    edited("dash_single_file", &[(period, &(p0 + &p1))])
}

/// Deux Period du même fichier (Ruling 23) : chacune ne prend que les segments du `sidx` qui
/// recouvrent son intervalle ; les autres sont comptés.
#[covers("DASH.PERIOD.01", "DASH.SEG.04")]
#[test]
fn periods_share_one_file() {
    let source = |m: &dyn MediaFile| -> Vec<(u32, u64)> {
        rows(m)
            .iter()
            .map(|r| {
                (
                    r.dash.unwrap().period,
                    r.source_range.as_ref().unwrap().start,
                )
            })
            .collect()
    };
    let whole = corpus("dash_single_file");
    let m = whole.indexed(0);
    let at: Vec<u64> = source(&*m).iter().map(|x| x.1).collect();
    assert_eq!(count(&messages(&*m), "dash-sidx-outside-period"), 0);
    m.close();
    // Limite sur un segment, puis au milieu du 3e (dans les deux Period).
    for (first, want, frames_want) in [
        (6, vec![(0, 0), (0, 1), (0, 2), (1, 3), (1, 4), (1, 5)], 300),
        (
            5,
            vec![(0, 0), (0, 1), (0, 2), (1, 2), (1, 3), (1, 4), (1, 5)],
            350,
        ),
    ] {
        let env = shared_file(first);
        let m = env.indexed(0);
        assert_eq!(
            source(&*m),
            want.iter().map(|&(p, k)| (p, at[k])).collect::<Vec<_>>()
        );
        assert_eq!(frames(&*m), frames_want);
        let rows = rows(&*m);
        assert_eq!(rows[3].seq, 1 << 32);
        // Temps déclarés : la part du segment dans sa Period, sans recouvrement.
        let mut at = 0.0;
        for r in &rows {
            assert!((r.declared_start.unwrap() - at).abs() < 1e-3, "{first} s");
            at += r.declared_duration.unwrap();
        }
        assert!((at - 12.0).abs() < 1e-3);
        assert!((rows[3].declared_start.unwrap() - f64::from(first)).abs() < 1e-3);
        let msgs = messages(&*m);
        assert_continuous(&msgs);
        let out: Vec<_> = msgs
            .iter()
            .filter(|x| x.id == "dash-sidx-outside-period")
            .map(|x| {
                assert_eq!(x.severity, Severity::Info);
                (param(x, "period").cloned(), param(x, "count").cloned())
            })
            .collect();
        let kept = |p: u32| want.iter().filter(|x| x.0 == p).count() as u64;
        assert_eq!(
            out,
            [0, 1].map(|p| (
                Some(Param::UInt(u64::from(p))),
                Some(Param::UInt(6 - kept(p)))
            ))
        );
        m.close();
    }
}

/// (Period, nombre) de chaque constat `id`, tous des Informations.
fn per_period(msgs: &[StoredMessage], id: &str) -> Vec<(u64, u64)> {
    let uint = |m: &StoredMessage, name: &str| match param(m, name) {
        Some(Param::UInt(n)) => *n,
        p => panic!("{name} : {p:?}"),
    };
    msgs.iter()
        .filter(|m| m.id == id)
        .map(|m| {
            assert_eq!(m.severity, Severity::Info);
            (uint(m, "period"), uint(m, "count"))
        })
        .collect()
}

/// Limite de Period arrondie dans le MPD (Ruling 24) : un recouvrement d'une milliseconde au plus
/// ne répète pas le segment, d'un côté comme de l'autre ; au-delà, il est dans les deux tables,
/// et chaque Period le dit.
#[covers("DASH.PERIOD.01", "DASH.SEG.04")]
#[test]
fn rounded_period_limit_does_not_repeat_a_segment() {
    // Segments de 2 s : limite exacte à 6 s.
    for (us, periods, straddling) in [
        (6_000_000, [3, 3], false),
        (6_000_300, [3, 3], false),
        (5_999_700, [3, 3], false),
        (6_001_000, [3, 3], false),
        (5_999_000, [3, 3], false),
        (6_001_001, [4, 3], true),
        (5_998_999, [3, 4], true),
        (5_000_000, [3, 4], true),
    ] {
        let env = shared_file_at(us);
        let m = env.indexed(0);
        let r = rows(&*m);
        let got = [0, 1].map(|p| r.iter().filter(|r| r.dash.unwrap().period == p).count());
        assert_eq!(got, periods, "limite à {us} us");
        assert_eq!(frames(&*m) as usize, r.len() * PER_SEGMENT);
        let msgs = messages(&*m);
        assert_continuous(&msgs);
        let want = if straddling {
            vec![(0, 1), (1, 1)]
        } else {
            Vec::new()
        };
        assert_eq!(
            per_period(&msgs, "dash-sidx-straddles-period"),
            want,
            "limite à {us} us"
        );
        m.close();
    }
}

/// Même fichier, même `indexRange`, même init : un seul index, lu une fois et partagé.
#[covers("DASH.PERIOD.01", "DASH.SEG.04")]
#[test]
fn shared_index_is_read_once() {
    let index = |env: &Env, path: &str| {
        let gets = env.gets(path);
        let want = Some("bytes=801-912".to_owned());
        gets.iter().filter(|r| **r == want).count()
    };
    let env = shared_file(6);
    let m = env.indexed(0);
    assert_eq!(rows(&*m).len(), 6);
    assert_eq!(index(&env, "/manifest-stream0.mp4"), 1);
    let mf = env.manifest();
    let r = mf.dash().unwrap().variant_reps[0];
    let get = |period| {
        env.indexes
            .get(RepRef { period, ..r })
            .expect("index gardé")
    };
    assert!(Arc::ptr_eq(&get(0), &get(1)));
    m.close();
    // Autre fichier : autre index.
    let env = second_file();
    let m = env.indexed(0);
    assert_eq!(index(&env, "/manifest-stream0.mp4"), 1);
    assert_eq!(index(&env, "/second.mp4"), 1);
    m.close();
}

/// `periods` Period d'une seconde, chacune sur `file(k)` : un index de 60 000 références d'une
/// seconde, dont une seule est dans la Period.
fn big_indexes(periods: usize, file: impl Fn(usize) -> String) -> (Env, String) {
    const REFS: usize = 60_000;
    let env = corpus("dash_single_file");
    let leaf = SidxLeaf {
        size: 8,
        duration: 1000,
        sap_type: 1,
    };
    let tree = sidx_tree(1, 1000, 0, &[vec![leaf; REFS]]);
    let range = format!("801-{}", 800 + top_level(&tree)[0].2);
    let data = std::fs::read(env.path("manifest-stream0.mp4")).unwrap();
    let data = [&data[..801], &tree].concat();
    let mut xml = String::new();
    for k in 0..periods {
        std::fs::write(env.path(&file(k)), &data).unwrap();
        write!(
            xml,
            r#"<Period duration="PT1S"><AdaptationSet id="0" contentType="video" mimeType="video/mp4"><Representation id="0" codecs="avc1.64001f" bandwidth="1000"><BaseURL>{}</BaseURL><SegmentBase indexRange="{range}"><Initialization range="0-800"/></SegmentBase></Representation></AdaptationSet></Period>"#,
            file(k)
        )
        .unwrap();
    }
    let mpd = format!(
        r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011" minBufferTime="PT2S">{xml}</MPD>"#
    );
    std::fs::write(env.path("manifest.mpd"), mpd).unwrap();
    (env, format!("bytes={range}"))
}

/// Références lues sur toutes les Period bornées en tout, même presque toutes écartées (S25) :
/// au-delà, aucune table. Un index partagé n'est compté qu'une fois.
#[covers("DASH.PERIOD.01", "DASH.SEG.04")]
#[test]
fn sidx_references_are_bounded_across_periods() {
    let opened = |env: &Env| {
        env.try_open(&env.manifest(), VariantRef::Variant(0), env.input())
            .unwrap()
    };
    // 4 fichiers : 240 000 références.
    let (env, range) = big_indexes(5, |k| format!("f{k}.mp4"));
    let m = opened(&env);
    assert!(m.ott().unwrap().table.is_none());
    let msgs = messages(&*m);
    let over: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "dash-sidx-references-too-many")
        .collect();
    assert_eq!(over.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(over[0].severity, Severity::Error);
    assert_eq!(param(over[0], "count"), Some(&Param::UInt(240_000)));
    let reads = |env: &Env, k: usize| {
        let gets = env.gets(&format!("/f{k}.mp4"));
        gets.iter().filter(|r| r.as_deref() == Some(&range)).count()
    };
    assert_eq!([0, 1, 2, 3, 4].map(|k| reads(&env, k)), [1, 1, 1, 1, 0]);
    // L'index refusé n'est pas gardé.
    let r = env.manifest().dash().unwrap().variant_reps[0];
    let kept = |period| env.indexes.get(RepRef { period, ..r }).is_some();
    assert_eq!([0, 1, 2, 3].map(kept), [true, true, true, false]);
    m.close();
    // Le même fichier 5 fois : 60 000 références.
    let (env, _) = big_indexes(5, |_| "f0.mp4".to_owned());
    let m = opened(&env);
    let _ = wait_end(&*m);
    assert_eq!(rows(&*m).len(), 5);
    assert_eq!(reads(&env, 0), 1);
    assert_eq!(count(&messages(&*m), "dash-sidx-references-too-many"), 0);
    m.close();
}

/// Constats par Period bornés comme ceux du manifeste.
#[covers("DASH.PERIOD.01")]
#[test]
fn per_period_findings_are_capped() {
    const EMPTY: usize = ma_dash::MAX_FINDINGS_PER_MESSAGE + 7;
    let env = corpus("dash_template_number");
    let p = env.path("manifest.mpd");
    let text = std::fs::read_to_string(&p).unwrap();
    let empty = r#"<Period start="PT12.0S" duration="PT0.0S"><AdaptationSet id="0" contentType="video" mimeType="video/mp4"><SegmentList duration="2"/><Representation id="0" bandwidth="1"/></AdaptationSet></Period>"#;
    let text = text.replacen("</Period>", &format!("</Period>{}", empty.repeat(EMPTY)), 1);
    std::fs::write(&p, text).unwrap();
    let m = env.indexed(0);
    assert_eq!(rows(&*m).len(), SEGMENTS);
    let msgs = messages(&*m);
    assert_eq!(
        count(&msgs, "dash-period-no-segment"),
        ma_dash::MAX_FINDINGS_PER_MESSAGE
    );
    let capped: Vec<_> = msgs
        .iter()
        .filter(|x| {
            x.id == "dash-findings-capped"
                && param(x, "message") == Some(&Param::Text("dash-period-no-segment".into()))
        })
        .collect();
    assert_eq!(capped.len(), 1);
    assert_eq!(param(capped[0], "omitted"), Some(&Param::UInt(7)));
    m.close();
}

/// `WebM` : refusé avant toute requête, sans passer par la détection d'un TS.
#[covers("DASH.VAR.01")]
#[test]
fn webm_is_refused_without_a_request() {
    let env = edited(
        "dash_template_number",
        &[(r#"mimeType="video/mp4""#, r#"mimeType="video/webm""#)],
    );
    let mf = env.manifest();
    let before = env.server.requests().len();
    let e = env
        .try_open(&mf, VariantRef::Variant(0), env.input())
        .err()
        .unwrap();
    assert!(matches!(e, OpenError::Unrecognized), "{e:?}");
    assert_eq!(env.server.requests().len(), before);
}

/// Durée de Period inconnue : aucune limite haute.
#[covers("DASH.SEG.04")]
#[test]
fn unknown_period_duration_keeps_the_end() {
    let env = edited(
        "dash_single_file",
        &[
            (r#"mediaPresentationDuration="PT12.0S""#, ""),
            (
                "<SegmentBase ",
                r#"<SegmentBase timescale="12800" presentationTimeOffset="51200" "#,
            ),
        ],
    );
    let m = env.indexed(0);
    let r = rows(&*m);
    assert_eq!(r.len(), 4, "les 2 segments avant 4 s sont exclus");
    assert_eq!(r[0].declared_start, Some(0.0));
    assert_eq!(count(&messages(&*m), "dash-sidx-outside-period"), 1);
    m.close();
}

/// Instants extrêmes : ni débordement ni panique ; Period sans aucun segment, signalée.
#[covers("DASH.PERIOD.01", "DASH.SEG.04")]
#[test]
fn period_without_segment_is_reported() {
    let env = edited(
        "dash_single_file",
        &[(
            "<SegmentBase ",
            r#"<SegmentBase timescale="1" presentationTimeOffset="18446744073709551615" "#,
        )],
    );
    let m = env.indexed(0);
    assert_eq!(rows(&*m).len(), 0);
    let msgs = messages(&*m);
    assert_eq!(count(&msgs, "dash-sidx-outside-period"), 1);
    assert_eq!(count(&msgs, "dash-period-no-segment"), 1);
    m.close();
    // Period du milieu sans segment (`SegmentList` vide) : signalée, la suivante est analysée.
    let env = same_codec_periods("p1/h-");
    let p = env.path("manifest.mpd");
    let text = std::fs::read_to_string(&p).unwrap();
    let empty = r#"<Period id="vide" start="PT12.0S" duration="PT0.0S"><AdaptationSet id="0" contentType="video" mimeType="video/mp4"><SegmentList duration="2"/><Representation id="0" bandwidth="1"/></AdaptationSet></Period>"#;
    std::fs::write(
        &p,
        text.replacen("</Period>", &format!("</Period>{empty}"), 1),
    )
    .unwrap();
    for k in 1..=5 {
        std::fs::copy(
            env.path(&format!("seg-0-{k}.m4s")),
            env.path(&format!("p1/h-{k}.m4s")),
        )
        .unwrap();
    }
    std::fs::copy(env.path("init-0.m4s"), env.path("p1/h-init.m4s")).unwrap();
    let m = env.indexed(0);
    assert_eq!(rows(&*m).len(), 11);
    assert_eq!(frames(&*m), 550);
    let msgs = messages(&*m);
    let empty: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "dash-period-no-segment")
        .collect();
    assert_eq!(empty.len(), 1);
    assert_eq!(empty[0].severity, Severity::Info);
    assert_eq!(param(empty[0], "period"), Some(&Param::UInt(1)));
    m.close();
}

/// `dash_single_file` en deux Period, la 2e sur une copie (`/second.mp4`).
fn second_file() -> Env {
    let env = shared_file(6);
    std::fs::copy(env.path("manifest-stream0.mp4"), env.path("second.mp4")).unwrap();
    let p = env.path("manifest.mpd");
    let text = std::fs::read_to_string(&p).unwrap();
    let at = text.rfind("manifest-stream0.mp4").unwrap();
    let (a, b) = text.split_at(at);
    let b = b.replacen("manifest-stream0.mp4", "second.mp4", 1);
    std::fs::write(&p, format!("{a}{b}")).unwrap();
    env
}

/// Index d'une Period suivante illisible au niveau HTTP : la cause est dite, avec l'arrêt.
#[covers("DASH.PERIOD.01", "DASH.SEG.04")]
#[test]
fn broken_index_of_a_later_period_keeps_its_cause() {
    let env = second_file();
    env.server.fault("/second.mp4", Fault::CutAfter(10));
    let m = env.indexed(0);
    assert_eq!(rows(&*m).len(), 3);
    let msgs = messages(&*m);
    assert_eq!(count(&msgs, "dash-period-no-match"), 1);
    let cause: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "dash-index-unreachable")
        .collect();
    assert_eq!(cause.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(
        param(cause[0], "error"),
        Some(&Param::Text("protocol".into()))
    );
    m.close();
}

/// Annulation pendant la lecture de l'index, de la 1re Period ou d'une suivante : `Abandoned`,
/// jamais une suite écourtée.
#[covers("DASH.SEG.04", "DASH.SEG.06")]
#[test]
fn cancel_during_index_read_abandons() {
    for file in ["/manifest-stream0.mp4", "/second.mp4"] {
        let env = second_file();
        env.server.fault(file, Fault::Stall);
        let mf = env.manifest();
        let e = std::thread::scope(|s| {
            let open = s.spawn(|| env.try_open(&mf, VariantRef::Variant(0), env.input()).err());
            let t0 = Instant::now();
            while env.gets(file).is_empty() {
                assert!(t0.elapsed() < Duration::from_secs(30), "{file} : pas lu");
                std::thread::sleep(Duration::from_millis(5));
            }
            env.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            open.join().unwrap()
        });
        assert!(matches!(e, Some(OpenError::Abandoned)), "{file} : {e:?}");
    }
}

/// Pas de suite : l'analyse s'arrête à la fin de la Period, avec le message.
#[covers("DASH.PERIOD.01")]
#[test]
fn chain_stops_with_a_message() {
    let env = edited(
        "dash_multiperiod",
        &[(
            r#"<Representation id="p1-0" mimeType="video/mp4""#,
            r#"<Representation id="p1-0" mimeType="video/mp2t""#,
        )],
    );
    let m = env.indexed(0);
    assert_eq!(rows(&*m).len(), 6);
    assert_eq!(frames(&*m), 300);
    let msgs = messages(&*m);
    let end: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "dash-period-no-match")
        .collect();
    assert_eq!(end.len(), 1);
    assert_eq!(param(end[0], "period"), Some(&Param::UInt(1)));
    m.close();
}

// ------------------------------------------------------------------ TS, audio, chiffrement

/// Messages TR 101 290 : identifiant, octet, paramètres.
fn tr(msgs: &[StoredMessage]) -> Vec<String> {
    msgs.iter()
        .filter(|m| m.family == Family::Tr101290)
        .map(|m| format!("{} {:?} {:?}", m.id, m.offset, m.params))
        .collect()
}

#[covers("DASH.VAR.02")]
#[test]
fn ts_representation_like_hls() {
    let env = corpus("dash_ts");
    let dash = env.indexed(0);
    assert!(matches!(dash.format(), FormatKind::Ts { .. }));
    let hls_file = corpus_file("hls_ts_ref");
    let hls_server = TestServer::start(hls_file.parent().unwrap().to_path_buf());
    let master = hls_file.file_name().unwrap().to_str().unwrap();
    let mf = open_manifest(
        &Location::Url(hls_server.url(master)),
        &env.resolver,
        &AtomicBool::new(false),
    )
    .unwrap();
    let hls = env
        .try_open(&mf, VariantRef::Variant(0), env.input())
        .unwrap();
    wait_end(&*hls).unwrap();
    assert_eq!(frames(&*dash), manifest("dash_ts").frames);
    assert_eq!(frames(&*dash), frames(&*hls));
    let info = |m: &dyn MediaFile| {
        (0..frames(m))
            .map(|i| m.frame_info(video(m), i).unwrap().unwrap().offset)
            .collect::<Vec<_>>()
    };
    assert_eq!(info(&*dash), info(&*hls));
    let (d, h) = (messages(&*dash), messages(&*hls));
    assert_ne!(tr(&h), Vec::<String>::new(), "comparaison non vide");
    assert_eq!(tr(&d), tr(&h));
    assert_eq!(count(&d, "ott-segment-lost"), 0);
    let numbers: Vec<_> = rows(&*dash)
        .iter()
        .map(|r| r.dash.unwrap().number)
        .collect();
    assert_eq!(numbers, (0..6).map(Some).collect::<Vec<_>>());
    dash.close();
    hls.close();
}

/// Period TS mises bout à bout : une discontinuité déclarée au 1er segment de la 2e, horloge
/// reprise à zéro sans défaut de continuité.
#[covers("DASH.PERIOD.01", "DASH.VAR.02", "SEG.DISC.01")]
#[test]
fn ts_periods_joined_with_a_discontinuity() {
    let mut spec = DashSpec::new("dash_ts");
    let text = std::fs::read_to_string(corpus_file("dash_ts")).unwrap();
    let (a, b) = (
        text.find("<Period").unwrap(),
        text.find("</Period>").unwrap() + "</Period>".len(),
    );
    let first = &text[a..b];
    let second = first.replacen(r#"id="0" start="PT0.0S""#, r#"id="1" start="PT12S""#, 1);
    spec.edits.push(MpdEdit::Replace {
        from: "PT12.0S".into(),
        to: "PT24.0S".into(),
    });
    spec.edits.push(MpdEdit::InsertAfter {
        anchor: "</Period>".into(),
        xml: second,
    });
    let env = env(&spec);
    let m = env.indexed(0);
    let rows = rows(&*m);
    assert_eq!(rows.len(), 12);
    let marked = |f: &dyn Fn(&SegmentRow) -> bool| {
        (0..rows.len()).filter(|&i| f(&rows[i])).collect::<Vec<_>>()
    };
    assert_eq!(marked(&|r| r.marks.discontinuity), [6]);
    assert_eq!(marked(&|r| r.marks.period_change), [6]);
    assert_eq!(frames(&*m), 600);
    assert_eq!(count(&messages(&*m), "ts-cc-gap"), 0);
    m.close();
}

/// Init d'un TS (PAT et PMT à part) dans chaque Period : une seule discontinuité à la jonction,
/// au 1er octet de l'init.
#[covers("DASH.PERIOD.01", "DASH.VAR.02", "SEG.DISC.01")]
#[test]
fn ts_periods_with_init_have_one_discontinuity() {
    let mut spec = DashSpec::new("dash_ts");
    let text = std::fs::read_to_string(corpus_file("dash_ts")).unwrap();
    let (a, b) = (
        text.find("<Period").unwrap(),
        text.find("</Period>").unwrap() + "</Period>".len(),
    );
    let first = text[a..b].replace(
        r#"startNumber="0""#,
        r#"startNumber="0" initialization="init.ts""#,
    );
    let second = first.replacen(r#"id="0" start="PT0.0S""#, r#"id="1" start="PT12S""#, 1);
    for (from, to) in [
        (text[a..b].to_owned(), first + &second),
        ("PT12.0S".into(), "PT24.0S".into()),
    ] {
        spec.edits.push(MpdEdit::Replace { from, to });
    }
    let env = env(&spec);
    // SDT, PAT et PMT en tête d'un segment de FFmpeg.
    let seg = std::fs::read(env.path("v0/seg0.ts")).unwrap();
    std::fs::write(env.path("init.ts"), &seg[..3 * 188]).unwrap();
    let m = env.indexed(0);
    let table = Arc::clone(m.ott().unwrap().table.as_ref().unwrap());
    let inits = table.inits();
    assert_eq!(inits.len(), 2);
    assert_eq!(table.discontinuities().to_vec(), [inits[1].virt.start]);
    assert_eq!(frames(&*m), 600);
    let index = m.ts_index().unwrap();
    let v = u16::try_from(video(&*m)).unwrap();
    assert_eq!(index.segments(v).len(), 2);
    assert_eq!(count(&messages(&*m), "ts-cc-gap"), 0);
    m.close();
}

#[covers("DASH.VAR.03")]
#[test]
fn audio_representation_table_only() {
    let env = corpus("dash_template_number");
    let m = env
        .try_open(&env.manifest(), VariantRef::Rendition(0), env.input())
        .unwrap();
    assert_eq!(m.ott().unwrap().variant, Some(VariantRef::Rendition(0)));
    // Le modèle en décrit 6 (12 s de 2 s) ; FFmpeg a écrit un 7e fichier, de reste.
    assert_eq!(rows(&*m).len(), 6);
    assert!(m.videos().is_empty());
    assert!(matches!(m.index_end(), Some(Ok(()))));
    let msgs = messages(&*m);
    let m9: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "ott-audio-rendition-m9")
        .collect();
    assert_eq!(m9.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(param(m9[0], "name"), Some(&Param::Text("2".into())));
    assert_eq!(m9[0].family, Family::Dash);
    m.close();
}

#[covers("DASH.VAR.01")]
#[test]
fn encryption_from_content_protection() {
    let m = corpus("dash_protected").manifest();
    let k = m.variants[0].encryption.as_ref().expect("protégée");
    assert_eq!(k.method, "cenc");
    assert_eq!((&k.uri, &k.iv), (&None, &None));
    assert!(
        k.keyformat.as_deref().unwrap().starts_with("urn:uuid:"),
        "{k:?}"
    );
    let clear = corpus("dash_template_number").manifest();
    assert!(clear.variants.iter().all(|v| v.encryption.is_none()));
}

// ------------------------------------------------------------------ fichier unique

/// Serveur qui ignore `Range` : le fichier d'une Representation est envoyé une fois, index et
/// segments compris (Ruling 18).
#[covers("DASH.SEG.06", "DASH.SEG.04")]
#[test]
fn single_file_without_range_sent_once() {
    let env = corpus("dash_single_file");
    env.server.fault("/manifest-stream0.mp4", Fault::NoRange);
    let m = env.indexed(0);
    assert_eq!(per_segment(&*m), vec![PER_SEGMENT; SEGMENTS]);
    assert_eq!(env.gets("/manifest-stream0.mp4").len(), 1);
    // Rouverte dans la même session (index et fichier gardés) : aucune requête de plus.
    // (`close` lève le jeton de la session : les deux médias se ferment à la fin.)
    let again = env.indexed(0);
    assert_eq!(frames(&*again), 300);
    assert_eq!(env.gets("/manifest-stream0.mp4").len(), 1);
    m.close();
    again.close();
}

/// Fichier au-delà de la borne d'un corps entier : signalé à chaque segment, demandé une fois.
#[covers("DASH.SEG.06", "SEG.MISSING.01")]
#[test]
fn oversized_file_without_range_is_reported() {
    let env = corpus("dash_single_file");
    // Index lu tant que le serveur sert les plages (contrôle de fond) ; il cesse ensuite.
    let _first = env.indexed(0);
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(env.path("manifest-stream0.mp4"))
        .unwrap();
    f.set_len(MAX_UNRANGED_BYTES + 1).unwrap();
    drop(f);
    env.server.fault("/manifest-stream0.mp4", Fault::NoRange);
    let before = env.gets("/manifest-stream0.mp4").len();
    // Même index, fichiers entiers neufs : le serveur est à redécouvrir.
    let fresh = Arc::new(DashIndexes::default());
    let r = env.manifest().dash().unwrap().variant_reps[0];
    fresh.insert(r, env.indexes.get(r).expect("index gardé"));
    let mut input = env.input();
    input.dash_indexes = Some(fresh);
    let e = env.try_open(&env.manifest(), VariantRef::Variant(0), input);
    let e = e.err().expect("aucun octet lisible");
    assert!(
        matches!(
            &e,
            OpenError::Io(IoError::Net {
                kind: NetErrorKind::TooLarge,
                ..
            })
        ),
        "{e:?}"
    );
    assert_eq!(env.gets("/manifest-stream0.mp4").len(), before + 1);
}

/// Segments dans l'ordre des références du `sidx`, offsets ni croissants ni disjoints.
#[covers("DASH.SEG.06", "DASH.SEG.04")]
#[test]
fn sidx_segments_in_reference_order() {
    let env = corpus("dash_single_file");
    // Deux segments du milieu échangés dans l'index : offsets non croissants.
    let mf = env.manifest();
    let d = mf.dash().unwrap();
    let r = d.variant_reps[0];
    let segs = d.segments(r).unwrap();
    let index = ma_open::ott::read_sidx_index(
        &segs.file().unwrap(),
        segs.base().unwrap(),
        &env.resolver,
        None,
        &AtomicBool::new(false),
    )
    .unwrap();
    let mut swapped = index.clone();
    swapped.segments.swap(2, 3);
    swapped.segments[5].range = swapped.segments[0].range;
    env.indexes.insert(r, Arc::new(swapped.clone()));
    let m = env.indexed(0);
    let rows = rows(&*m);
    for (row, s) in rows.iter().zip(&swapped.segments) {
        assert_eq!(
            row.source_range,
            Some(s.range.start..s.range.end_incl + 1),
            "ordre des références"
        );
    }
    assert!(rows.windows(2).all(|w| w[0].virt.end == w[1].virt.start));
    assert!(rows.iter().all(|r| missing(r).is_none()));
    m.close();
}

/// Fichier unique dont l'index de la variante 0 a un `sidx` fils vide.
fn with_empty_child() -> Env {
    let leaf = SidxLeaf {
        size: 100,
        duration: 90_000,
        sap_type: 1,
    };
    let tree = sidx_tree(1, 90_000, 0, &[vec![leaf], vec![], vec![leaf]]);
    let env = corpus("dash_single_file");
    let file = std::fs::read(env.path("manifest-stream0.mp4")).unwrap();
    let top = top_level(&tree)[0].2;
    std::fs::write(
        env.path("manifest-stream0.mp4"),
        [&file[..801], &tree].concat(),
    )
    .unwrap();
    let mpd = std::fs::read_to_string(env.path("manifest.mpd")).unwrap();
    let mpd = mpd.replacen("801-912", &format!("801-{}", 800 + top), 1);
    std::fs::write(env.path("manifest.mpd"), mpd).unwrap();
    env
}

/// `sidx` fils sans référence parmi d'autres (revue T7, N3) : signalé, les autres lus.
#[covers("DASH.SEG.04")]
#[test]
fn empty_child_sidx_is_reported() {
    let env = with_empty_child();
    let m = env
        .try_open(&env.manifest(), VariantRef::Variant(0), env.input())
        .unwrap();
    let _ = wait_end(&*m);
    assert_eq!(rows(&*m).len(), 2);
    let msgs = messages(&*m);
    let empty: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "dash-sidx-empty-child")
        .collect();
    assert_eq!(empty.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(empty[0].severity, Severity::Warning);
    assert_eq!(param(empty[0], "count"), Some(&Param::UInt(1)));
    m.close();
}

/// Index illisible : la Representation de départ n'a pas de table, avec le constat ; index
/// injoignable : l'erreur réseau.
#[covers("DASH.SEG.04", "DASH.SEG.06")]
#[test]
fn unreadable_index() {
    let env = edited("dash_single_file", &[("801-912", "0-100")]);
    let m = env.indexed(0);
    assert!(m.ott().unwrap().table.is_none());
    let msgs = messages(&*m);
    assert_eq!(count(&msgs, "dash-index-range-invalid"), 1);
    m.close();
    let env = corpus("dash_single_file");
    env.server.fault("/manifest-stream0.mp4", Fault::NotFound);
    let e = env.try_open(&env.manifest(), VariantRef::Variant(0), env.input());
    let e = e.err().unwrap();
    assert!(
        matches!(
            &e,
            OpenError::Io(IoError::Net {
                kind: NetErrorKind::Status(404),
                ..
            })
        ),
        "{e:?}"
    );
}

// ------------------------------------------------------------------ bornes, reconstitués

/// Bornes du plan : segments et octets d'URI, un message et aucune table.
#[covers("SEG.TABLE.01", "DASH.SEG.06")]
#[test]
fn plan_bounds_are_reported() {
    // Deux Period de 150 000 segments : au-delà de `MAX_SEGMENTS` seulement ensemble.
    let p = |id: &str| {
        format!(
            r#"<Period id="{id}" duration="PT150000S"><AdaptationSet id="1" contentType="video" mimeType="video/mp4"><SegmentTemplate media="$Number$.m4s" duration="1"/><Representation id="v" bandwidth="1"/></AdaptationSet></Period>"#
        )
    };
    let long = format!("http://h/{}/", "a".repeat(8_000));
    let cases = [
        (p("a") + &p("b"), "ott-too-many-segments"),
        (
            format!(
                r#"<BaseURL>{long}</BaseURL><Period duration="PT20000S"><AdaptationSet contentType="video" mimeType="video/mp4"><SegmentTemplate media="$Number$.m4s" duration="1"/><Representation id="v" bandwidth="1"/></AdaptationSet></Period>"#
            ),
            "dash-segment-uris-too-large",
        ),
    ];
    for (body, id) in cases {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("manifest.mpd"),
            format!(
                r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" profiles="urn:mpeg:dash:profile:isoff-live:2011" minBufferTime="PT2S">{body}</MPD>"#
            ),
        )
        .unwrap();
        let env = env_at(dir);
        let m = env.indexed(0);
        assert!(m.ott().unwrap().table.is_none(), "{id}");
        let msgs = messages(&*m);
        assert_eq!(count(&msgs, id), 1, "{:?}", ids(&msgs));
        let asked = env.server.requests();
        assert!(
            asked.iter().all(|(_, p, _)| p == "/manifest.mpd"),
            "aucun segment demandé : {asked:?}"
        );
        m.close();
    }
}

/// Segments reconstitués : autour de ceux du MPD, avec leur init et leur Period.
#[covers("DASH.SEG.06")]
#[test]
fn reconstructed_segments_take_the_edge_init() {
    // Le MPD part du numéro 2 et s'arrête au 5 : 1 et 6 sont reconstitués.
    let env = edited(
        "dash_template_number",
        &[
            (r#"startNumber="1""#, r#"startNumber="2""#),
            ("PT12.0S", "PT8.0S"),
        ],
    );
    let plan = |n: u32| SegmentPlan {
        seq: u64::from(n),
        uri: env.server.url(&format!("/seg-0-{n}.m4s")),
        origin: SegmentOrigin::Reconstructed,
        declared_start: None,
        declared_duration: None,
        byterange: None,
        discontinuity: false,
        gap: false,
        key: None,
        init: None,
        dash: None,
    };
    let mut input = env.input();
    input.reconstructed = Some(Arc::new(Reconstructed {
        before: vec![plan(1)],
        after: vec![plan(6)],
        via: Discovery::Probe,
    }));
    let m = env
        .try_open(&env.manifest(), VariantRef::Variant(0), input)
        .unwrap();
    wait_end(&*m).unwrap();
    let rows = rows(&*m);
    assert_eq!(rows.len(), SEGMENTS);
    assert!(rows.iter().all(|r| r.init == Some(0)));
    for k in [0, 5] {
        assert_eq!(rows[k].origin, SegmentOrigin::Reconstructed);
        assert_eq!(
            rows[k].dash,
            Some(DashSeg {
                period: 0,
                number: None,
                time: None
            })
        );
    }
    assert_eq!(frames(&*m), 300);
    m.close();
}

/// Annulée avant d'ouvrir : `Abandoned`, aucune requête de segment.
#[covers("DASH.SEG.06")]
#[test]
fn cancelled_open_is_abandoned() {
    let env = corpus("dash_template_number");
    let mf = env.manifest();
    let before = env.server.requests().len();
    env.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    let e = env.try_open(&mf, VariantRef::Variant(0), env.input());
    assert!(matches!(e.err().unwrap(), OpenError::Abandoned));
    assert_eq!(env.server.requests().len(), before);
}

/// Les boîtes d'un segment `mediaRange` ou d'un `sidx` sont lues telles quelles : le 1er octet de
/// chaque ligne d'un fichier unique est un `moof`.
#[covers("DASH.SEG.06")]
#[test]
fn single_file_rows_start_on_moof() {
    let env = corpus("dash_single_file");
    let bytes = std::fs::read(env.path("manifest-stream0.mp4")).unwrap();
    assert_eq!(find_boxes(&bytes, &[*b"moof"]).len(), SEGMENTS);
    let m = env.indexed(0);
    for r in rows(&*m) {
        let at = r.source_range.unwrap().start as usize;
        assert_eq!(&bytes[at + 4..at + 8], b"moof");
    }
    let file: Url = env.server.url("/manifest-stream0.mp4");
    assert!(rows(&*m).iter().all(|r| r.uri == file.as_str()));
    m.close();
}

/// Constats d'index d'une session qui les rassemble : dits une fois par Representation, que ce
/// soit l'ouverture ou le contrôle qui lise l'index le premier.
#[covers("DASH.SEG.04")]
#[test]
fn index_findings_said_once_per_session() {
    const IDS: [&str; 2] = ["dash-sidx-empty-child", "dash-index-not-kept"];
    for open_first in [true, false] {
        let mut env = with_empty_child();
        // Rien n'est gardé : chaque lecture relit, et aurait tout redit.
        env.indexes = Arc::new(DashIndexes::with_limit(0));
        let said: Arc<std::sync::Mutex<Vec<Message>>> = Arc::default();
        let to = Arc::clone(&said);
        env.indexes
            .on_finding(Arc::new(move |m| to.lock().unwrap().push(m)));
        let m = env.manifest();
        let open = || {
            let media = env
                .try_open(&m, VariantRef::Variant(0), env.input())
                .unwrap();
            let _ = wait_end(&*media);
            assert!(
                messages(&*media)
                    .iter()
                    .all(|x| !IDS.contains(&x.id.as_str()))
            );
        };
        let control = || {
            ma_open::ott::DashControl::run(
                &m,
                &ma_open::ott::ControlOptions::default(),
                &env.indexes,
                &env.resolver,
                &AtomicBool::new(false),
                &mut |e| {
                    if let ma_open::ott::ControlEvent::Message(m) = e {
                        said.lock().unwrap().push(m);
                    }
                },
            );
        };
        if open_first {
            open();
        }
        control();
        open();
        control();
        let said = said.lock().unwrap();
        for (id, of) in [(IDS[0], 1), (IDS[1], 1)] {
            let found: Vec<_> = said
                .iter()
                .filter(|x| x.id == id && x.params.contains(&("variant", Param::UInt(0))))
                .collect();
            assert_eq!(found.len(), of, "{id}, ouverture d'abord : {open_first}");
        }
    }
}

/// Index illisible : dit une fois, la Representation reste ouvrable (sans table) à chaque fois.
#[covers("DASH.SEG.04", "DASH.SEG.06")]
#[test]
fn unreadable_index_said_once_per_session() {
    let env = edited("dash_single_file", &[("801-912", "0-100")]);
    let said: Arc<std::sync::Mutex<Vec<Message>>> = Arc::default();
    let to = Arc::clone(&said);
    env.indexes
        .on_finding(Arc::new(move |m| to.lock().unwrap().push(m)));
    for _ in 0..2 {
        let m = env.indexed(0);
        assert!(m.ott().unwrap().table.is_none());
        assert_eq!(count(&messages(&*m), "dash-index-range-invalid"), 0);
    }
    let said = said.lock().unwrap();
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].id, "dash-index-range-invalid");
    assert!(said[0].params.contains(&("variant", Param::UInt(0))));
    let r = env.manifest().dash().unwrap().variant_reps[0];
    assert!(matches!(
        env.indexes.state(r),
        ma_open::ott::IndexState::Failed(_)
    ));
}
