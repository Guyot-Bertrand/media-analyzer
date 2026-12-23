//! Syntaxe et alignement : arbres des jeux en vigueur et des unités, données Séquence et Image,
//! statistiques, grilles, alignement des autres pistes ; requêtes différées et annulables, entrée
//! non validée refusée.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{
    TestEngine, WAIT, engine_with_ffmpeg, engine_with_hooks, wait_index, wait_job, wait_state,
};
use ma_bits::{UnitTree, Value};
use ma_core::PicStructure;
use ma_engine::api::{
    Alignment, ApiError, FrameData, IoKind, JobId, JobResult, JobState, NodeValue, NotReadyReason,
    ParamSetName, ParamValue, PicStructureName, PtsOrderName, Reply, SessionId, SessionState,
    Severity, SyntaxFrame, SyntaxNodeView, UnitTreeView,
};
use ma_engine::{OffsetRead, TestHooks};
use ma_open::{MediaFile, SyntaxAccess};
use ma_store::ReadLane;
use ma_testkit::{TraceUnit, corpus_file, public_file, trace_headers};

/// Ouvre `path`, attend `Ready` puis la fin de l'indexation ; rend la session et la piste montrée.
fn open_indexed(t: &TestEngine, path: &Path) -> (SessionId, u32) {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    (s, shown(t))
}

fn shown(t: &TestEngine) -> u32 {
    t.session()
        .file
        .and_then(|f| f.video)
        .expect("piste montrée")
}

fn media(t: &TestEngine, s: SessionId) -> Arc<dyn MediaFile> {
    t.test_media(s).expect("média de la session")
}

fn access(t: &TestEngine, s: SessionId, video: u32) -> Arc<SyntaxAccess> {
    media(t, s).syntax(video).expect("syntaxe de la piste")
}

/// Résultat d'une tâche différée, attendu sans borne fixe (jusqu'à `WAIT`).
fn job_value(t: &TestEngine, s: SessionId, job: JobId) -> Result<JobResult, ApiError> {
    let deadline = Instant::now() + WAIT;
    loop {
        match t.job_result(s, job) {
            Err(ApiError::NotReady {
                reason: NotReadyReason::JobRunning,
            }) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            other => {
                return other.map(|a| {
                    assert_eq!(a.session, s);
                    a.value
                });
            }
        }
    }
}

/// Valeur d'une réponse, prise par `job_result` si elle est différée.
fn value<T>(t: &TestEngine, s: SessionId, reply: Reply<T>, take: fn(JobResult) -> Option<T>) -> T {
    match reply {
        Reply::Ready { session, value } => {
            assert_eq!(session, s);
            value
        }
        Reply::Deferred { session, job } => {
            assert_eq!(session, s);
            let r = job_value(t, s, job).expect("résultat différé");
            take(r).expect("résultat d'une autre requête")
        }
    }
}

fn syntax_frame(t: &TestEngine, s: SessionId, video: u32, n: u32) -> SyntaxFrame {
    let reply = t.syntax_frame(s, video, n).expect("syntaxe");
    value(t, s, reply, JobResult::into_syntax_frame)
}

fn frame_data(t: &TestEngine, s: SessionId, video: u32, n: u32) -> FrameData {
    let reply = t.frame_data(s, video, n).expect("données");
    let d = value(t, s, reply, JobResult::into_frame_data);
    assert_eq!((d.video, d.entry.decode_idx), (video, n));
    d
}

fn alignment(t: &TestEngine, s: SessionId, video: u32, pres: u32) -> Alignment {
    let reply = t.alignment(s, video, pres).expect("alignement");
    value(t, s, reply, JobResult::into_alignment)
}

/// Nœud comparé : nom, indices, offset, longueur, valeur.
type Node = (String, Vec<u32>, u64, u64, Option<NodeValue>);

fn engine_nodes(t: &UnitTree) -> Vec<Node> {
    t.nodes
        .iter()
        .map(|n| {
            let v = n.value.map(|v| match v {
                Value::U(value) => NodeValue::U { value },
                Value::S(value) => NodeValue::S { value },
                Value::Flag(value) => NodeValue::Flag { value },
                Value::Opaque => NodeValue::Opaque,
            });
            (
                n.name.to_owned(),
                n.idx.as_slice().to_vec(),
                n.bit_offset,
                n.bit_len,
                v,
            )
        })
        .collect()
}

fn view_nodes(t: &UnitTreeView) -> Vec<Node> {
    t.nodes
        .iter()
        .map(|n| {
            (
                n.name.clone(),
                n.idx.clone(),
                n.bit_offset,
                n.bit_len,
                n.value,
            )
        })
        .collect()
}

#[test]
fn syntax_frame_mirrors_the_engine_tree() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("es_h264"));
    let f = syntax_frame(&t, s, video, 0);
    let want = access(&t, s, video).frame(0, &|| false).expect("arbre");
    assert_eq!((f.video, f.decode_idx), (video, 0));
    assert_eq!(f.pres_idx, want.entry.pres_idx);
    assert_eq!(f.interpretable, want.syntax.interpretable);
    assert_eq!(f.omitted, want.syntax.omitted);
    assert_eq!(f.size as usize, want.au.len());
    assert_eq!(f.units.len(), want.syntax.units.len());
    for (got, want) in f.units.iter().zip(&want.syntax.units) {
        assert_eq!((got.offset, got.unit_type), (want.offset, want.unit_type));
        assert_eq!(view_nodes(&got.tree), engine_nodes(&want.tree));
        assert_eq!(got.tree.stream_len, want.tree.stream_len);
        assert_eq!(got.tree.capped, want.tree.capped);
    }
    assert_eq!(f.active.len(), want.syntax.active.len());
    for (got, want) in f.active.iter().zip(&want.syntax.active) {
        assert_eq!(
            (got.id, got.decode_idx, got.offset),
            (want.id, want.decode_idx, want.offset)
        );
        assert!(got.offset_known);
        assert_eq!(got.trees.len(), want.trees.len());
        for (g, w) in got.trees.iter().zip(&want.trees) {
            assert_eq!(view_nodes(&g.tree), engine_nodes(w));
            assert_eq!(g.tree.emulation, w.emulation());
        }
    }
    let kinds: Vec<_> = f.active.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [ParamSetName::Sps, ParamSetName::Pps]);
}

/// Moteur dont les lectures `read` de la place d'un jeu échouent sur `error`.
fn engine_failing(read: OffsetRead, error: ApiError) -> TestEngine {
    engine_with_hooks(TestHooks {
        offset_read: Some(Arc::new(move |r| (r == read).then(|| error.clone()))),
        ..TestHooks::default()
    })
}

/// `syntax_frame` de l'image `n`, réponse différée attendue : résultat ou erreur.
fn try_syntax_frame(
    t: &TestEngine,
    s: SessionId,
    video: u32,
    n: u32,
) -> Result<SyntaxFrame, ApiError> {
    match t.syntax_frame(s, video, n)? {
        Reply::Ready { value, .. } => Ok(value),
        Reply::Deferred { job, .. } => {
            job_value(t, s, job).map(|r| r.into_syntax_frame().expect("syntaxe"))
        }
    }
}

/// Messages `lifecycle-param-units-unknown` du journal : (image porteuse, cause).
fn units_unknown(t: &TestEngine) -> Vec<(ParamValue, ParamValue)> {
    t.lifecycle()
        .messages
        .into_iter()
        .filter(|m| m.message.id == "lifecycle-param-units-unknown")
        .map(|m| {
            assert_eq!(m.severity, Severity::Warning);
            let p = |n: &str| {
                m.message
                    .params
                    .iter()
                    .find(|(k, _)| k == n)
                    .expect(n)
                    .1
                    .clone()
            };
            (p("carrier"), p("cause"))
        })
        .collect()
}

/// Lecture des jeux de paramètres de la base en échec (crochet) : l'image est rendue quand
/// même, unités des jeux non situées (`offset_known` faux), octet du fichier de l'AU porteuse
/// gardé, arbres présents, échec noté au journal.
#[test]
fn unreadable_param_set_offset_degrades_to_unknown() {
    let t = engine_failing(
        OffsetRead::ParamSets,
        ApiError::Io {
            kind: IoKind::Modified,
            net: None,
        },
    );
    let (s, video) = open_indexed(&t, &corpus_file("es_h264"));
    let f = try_syntax_frame(&t, s, video, 0).expect("syntaxe rendue");
    let want = access(&t, s, video).frame(0, &|| false).expect("arbre");
    assert_eq!(f.active.len(), 2);
    assert_eq!(f.active.len(), want.syntax.active.len());
    for (got, want) in f.active.iter().zip(&want.syntax.active) {
        assert!(!got.offset_known, "{:?}", got.kind);
        assert_eq!(
            (got.id, got.decode_idx, got.offset),
            (want.id, want.decode_idx, want.offset)
        );
        assert_eq!(got.trees.len(), want.trees.len());
        for (g, w) in got.trees.iter().zip(&want.trees) {
            assert_eq!(g.offset, None, "unité non située");
            assert_ne!(g.tree.nodes.len(), 0, "arbre présent");
            assert_eq!(view_nodes(&g.tree), engine_nodes(w));
        }
    }
    assert_eq!(f.units.len(), want.syntax.units.len());
    let logged = units_unknown(&t);
    assert_eq!(logged.len(), 2, "{logged:?}");
    assert_eq!(logged[0].1, ParamValue::Text("api-io-modified".into()));
}

/// Lecture de l'AU qui porte les jeux en échec : même dégradation, l'image demandée rendue.
#[test]
fn unreadable_carrier_au_degrades_to_unknown() {
    let t = engine_failing(
        OffsetRead::Carrier,
        ApiError::Io {
            kind: IoKind::Modified,
            net: None,
        },
    );
    let (s, video) = open_indexed(&t, &corpus_file("es_h264"));
    let n = 3;
    let f = try_syntax_frame(&t, s, video, n).expect("syntaxe rendue");
    let elsewhere: Vec<_> = f.active.iter().filter(|a| a.decode_idx != n).collect();
    assert_ne!(elsewhere.len(), 0, "jeux portés par une autre image");
    for a in elsewhere {
        assert!(!a.offset_known, "{:?}", a.kind);
        assert!(a.trees.iter().all(|u| u.offset.is_none()));
        assert_ne!(a.trees.len(), 0);
    }
    assert_ne!(units_unknown(&t).len(), 0, "échec noté au journal");
    // L'image elle-même est gardée (octets lus par `syntax_bytes`).
    assert!(t.syntax_bytes(s, video, n).is_ok());
}

/// Annulation et base supprimée ne sont jamais dégradées : la requête échoue, rien au journal.
#[test]
fn cancelled_or_discarded_offset_read_fails_the_request() {
    for e in [
        ApiError::Cancelled,
        ApiError::Io {
            kind: IoKind::Discarded,
            net: None,
        },
    ] {
        let t = engine_failing(OffsetRead::ParamSets, e.clone());
        let (s, video) = open_indexed(&t, &corpus_file("es_h264"));
        assert_eq!(try_syntax_frame(&t, s, video, 0).map(|_| ()), Err(e));
        assert_eq!(units_unknown(&t), Vec::new());
    }
}

fn find<'a>(nodes: &'a [SyntaxNodeView], name: &str) -> Option<&'a SyntaxNodeView> {
    nodes.iter().find(|n| n.name == name)
}

#[test]
fn fault_is_a_message_reference() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("syn_sps_reserved"));
    let f = syntax_frame(&t, s, video, 0);
    let trees = f
        .active
        .iter()
        .flat_map(|a| a.trees.iter().map(|u| &u.tree))
        .chain(f.units.iter().map(|u| &u.tree));
    let leaf = trees
        .filter_map(|t| find(&t.nodes, "reserved_zero_2bits"))
        .find(|n| n.fault.is_some())
        .expect("feuille reserved_zero_2bits fautive");
    let fault = leaf.fault.as_ref().unwrap();
    assert_eq!(fault.id, "syn-h264-sps-reserved-zero");
    let param = |k: &str| {
        fault
            .params
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(
        param("clause"),
        Some(ParamValue::Text("H.264 §7.4.2.1.1".to_owned()))
    );
    assert_eq!(param("value"), Some(ParamValue::Int(3)));
}

#[test]
fn uncommitted_entry_is_not_ready() {
    let t = engine_with_hooks(TestHooks {
        store_options: Some(Arc::new(|o| o.commit_delay = Duration::from_secs(2))),
        ..TestHooks::default()
    });
    let s = t.open(&corpus_file("es_h264"), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let video = shown(&t);
    let src = media(&t, s).source(video).expect("source");
    let last = src.len() - 1;
    assert_eq!(
        t.syntax_frame(s, video, last),
        Err(ApiError::NotReady {
            reason: NotReadyReason::NotCommitted
        })
    );
    assert_eq!(
        t.frame_data(s, video, last),
        Err(ApiError::NotReady {
            reason: NotReadyReason::NotCommitted
        })
    );
    wait_index(&t, &t.rx);
    // L'écrivain valide après son délai : la même entrée finit par répondre.
    let deadline = Instant::now() + WAIT;
    let reply = loop {
        match t.syntax_frame(s, video, last) {
            Err(ApiError::NotReady {
                reason: NotReadyReason::NotCommitted,
            }) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            other => break other.expect("syntaxe après validation"),
        }
    };
    let f = value(&t, s, reply, JobResult::into_syntax_frame);
    assert_eq!(f.decode_idx, last);
}

/// `n` images H.264 fabriquées, une seule IDR (la 1re) : aucun autre point de reprise.
mod avc {
    use ma_bits::{BitWriter, escape};

    fn nal(header: u8, w: BitWriter) -> Vec<u8> {
        let mut v = vec![header];
        v.extend(escape(&w.finish()));
        v
    }

    /// SPS 0 Main, 20 × 15 macroblocs, POC de type 0 sur 6 bits.
    pub fn sps() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(8, 77);
        w.u(8, 0);
        w.u(8, 40);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.ue(2);
        w.ue(1);
        w.u(1, 0);
        w.ue(19);
        w.ue(14);
        w.u(1, 1);
        w.u(1, 1);
        w.u(1, 0);
        w.u(1, 0);
        nal(0x67, w)
    }

    /// SPS 0 entrelacé (PAFF), Main, `width_mbs` × `height_map_units`.
    pub fn sps_paff(width_mbs: u32, height_map_units: u32) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(8, 77);
        w.u(8, 0);
        w.u(8, 40);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.ue(2);
        w.ue(1);
        w.u(1, 0);
        w.ue(width_mbs - 1);
        w.ue(height_map_units - 1);
        w.u(1, 0); // frame_mbs_only_flag
        w.u(1, 0); // mb_adaptive_frame_field_flag
        w.u(1, 1);
        w.u(1, 0);
        w.u(1, 0);
        nal(0x67, w)
    }

    /// PPS 0 (CAVLC).
    pub fn pps() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(0);
        w.u(1, 0);
        w.u(1, 0);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.u(1, 0);
        w.u(2, 0);
        w.se(0);
        w.se(0);
        w.se(0);
        w.u(1, 1);
        w.u(1, 0);
        w.u(1, 0);
        nal(0x68, w)
    }

    /// Tranche d'image entière : IDR de type I (`frame` 0), sinon P de référence.
    pub fn slice(idr: bool, frame: u64) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(if idr { 7 } else { 5 });
        w.ue(0);
        w.u(4, frame % 16);
        if idr {
            w.ue(0);
        }
        w.u(6, (2 * frame) % 64);
        if !idr {
            w.u(1, 0);
            w.u(1, 0);
        }
        w.u(1, 0);
        if idr {
            w.u(1, 0);
        }
        w.se(0);
        w.ue(1);
        w.u(16, 0xA5A5);
        nal(if idr { 0x65 } else { 0x41 }, w)
    }

    /// Tranche d'un champ : IDR de type I, sinon P de référence ; 1er macrobloc, parité, lsb.
    pub fn field_slice(idr: bool, first_mb: u32, bottom: bool, lsb: u64) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(first_mb);
        w.ue(if idr { 7 } else { 5 });
        w.ue(0);
        w.u(4, 0);
        w.u(1, 1); // field_pic_flag
        w.u(1, u64::from(bottom));
        if idr {
            w.ue(0);
        }
        w.u(6, lsb % 64);
        if !idr {
            w.u(1, 0);
            w.u(1, 0);
        }
        w.u(1, 0);
        if idr {
            w.u(1, 0);
        }
        w.se(0);
        w.ue(1);
        w.u(16, 0xA5A5);
        nal(if idr { 0x65 } else { 0x41 }, w)
    }

    /// Tranche IDR dont les données portent `00 00 01` : un octet d'émulation est inséré.
    pub fn slice_with_zeros() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(7);
        w.ue(0);
        w.u(4, 0);
        w.ue(0);
        w.u(6, 0);
        w.u(1, 0);
        w.u(1, 0);
        w.se(0);
        w.ue(1);
        w.u(32, 0x0000_0001);
        w.u(16, 0xA5A5);
        nal(0x65, w)
    }

    /// Unités précédées d'un code de début de 4 octets.
    pub fn es(units: &[Vec<u8>]) -> Vec<u8> {
        let mut v = Vec::new();
        for u in units {
            v.extend_from_slice(&[0, 0, 0, 1]);
            v.extend_from_slice(u);
        }
        v
    }

    /// `n` images, une seule IDR (la 1re).
    pub fn long_gop(n: u64) -> Vec<u8> {
        let mut units = vec![sps(), pps()];
        for i in 0..n {
            units.push(slice(i == 0, i));
        }
        es(&units)
    }
}

/// Occupe la voie « requêtes » de la base pendant `ms` (lecteur ralenti : `SyntaxAccess` y lit
/// les jeux) ; rend une fois la voie prise. Poignée de main : `lane_reads` n'avance qu'une fois
/// le verrou de la voie pris.
fn hold_query_lane(
    t: &TestEngine,
    s: SessionId,
    ms: u32,
) -> std::thread::JoinHandle<Result<(), ma_store::StoreError>> {
    let store = Arc::clone(media(t, s).store());
    let reads = store.lane_reads(ReadLane::Query);
    let holder = Arc::clone(&store);
    let busy = std::thread::spawn(move || holder.sleep_on(ReadLane::Query, ms));
    let deadline = Instant::now() + WAIT;
    while store.lane_reads(ReadLane::Query) == reads {
        assert!(Instant::now() < deadline, "voie jamais prise");
        std::thread::yield_now();
    }
    busy
}

#[test]
fn slow_data_is_deferred_and_cancellable() {
    let t = engine_with_ffmpeg();
    let path = t.files.path().join("long.h264");
    std::fs::write(&path, avc::long_gop(6_000)).unwrap();
    let (s, video) = open_indexed(&t, &path);
    assert_eq!(media(&t, s).source(video).unwrap().len(), 6_000);
    let busy = hold_query_lane(&t, s, 1_500);
    let started = Instant::now();
    let first = t.frame_data(s, video, 5_000).expect("données");
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "{:?}",
        started.elapsed()
    );
    let Reply::Deferred { session, job: old } = first else {
        panic!("réponse non différée : {first:?}");
    };
    assert_eq!(session, s);
    let second = t.frame_data(s, video, 10).expect("données");
    let Reply::Deferred { job: new, .. } = second else {
        panic!("réponse non différée : {second:?}");
    };
    // La voie est toujours occupée : la seconde tourne encore.
    assert_eq!(
        t.job_result(s, new),
        Err(ApiError::NotReady {
            reason: NotReadyReason::JobRunning
        })
    );
    assert_eq!(wait_job(&t.rx, old, WAIT).state, JobState::Cancelled);
    assert_eq!(t.job_result(s, old), Err(ApiError::Cancelled));
    busy.join().expect("fil").expect("attente sur la voie");
    let d = match job_value(&t, s, new).expect("résultat de la seconde") {
        JobResult::FrameData { value } => value,
        other => panic!("résultat d'une autre requête : {other:?}"),
    };
    assert_eq!(d.entry.decode_idx, 10);
    // Lsb 2 × i sur 6 bits, suivi par le msb depuis l'IDR.
    assert_eq!(d.poc, Some(20));
}

#[test]
fn syntax_answers_name_their_session() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("es_h264"));
    match t.seq_stats(s, video).expect("statistiques") {
        Reply::Ready { session, .. } | Reply::Deferred { session, .. } => assert_eq!(session, s),
    }
    match t.syntax_frame(s, video, 0).expect("syntaxe") {
        Reply::Ready { session, .. } | Reply::Deferred { session, .. } => assert_eq!(session, s),
    }
    assert_eq!(
        t.syntax_frame(s, video + 1, 0),
        Err(ApiError::UnknownVideo { video: video + 1 })
    );
    let u = t.open(&corpus_file("es_h264"), None);
    assert_eq!(
        t.seq_stats(s, video),
        Err(ApiError::SessionClosed { session: s })
    );
    assert_eq!(
        t.syntax_bytes(s, video, 0),
        Err(ApiError::SessionClosed { session: s })
    );
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(u));
}

#[test]
fn syntax_bytes_are_those_loaded_by_syntax_frame() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("es_h264"));
    let not_loaded = Err(ApiError::NotReady {
        reason: NotReadyReason::AuNotLoaded,
    });
    // Absente : jamais lue sur le fil appelant.
    assert_eq!(t.syntax_bytes(s, video, 3), not_loaded);
    let f = syntax_frame(&t, s, video, 3);
    let want = access(&t, s, video).frame(3, &|| false).expect("arbre");
    let bytes = t.syntax_bytes(s, video, 3).expect("octets gardés");
    assert_eq!(&bytes[..], &want.au[..]);
    assert_eq!(bytes.len(), f.size as usize);
    // Les AU qui portent les jeux en vigueur sont gardées, chaque unité y est située.
    assert_eq!(f.active.len(), 2);
    for a in &f.active {
        let carrier = t.syntax_bytes(s, video, a.decode_idx).expect("AU du jeu");
        for u in &a.trees {
            let at = u.offset.expect("jeu situé dans son AU") as usize;
            let nal_type = carrier[at] & 0x1F;
            let want = match a.kind {
                ParamSetName::Sps => 7,
                ParamSetName::Pps => 8,
                other => panic!("jeu inattendu : {other:?}"),
            };
            assert_eq!(nal_type, want);
            assert!(at + u.tree.stream_len as usize <= carrier.len());
        }
    }
    // Au-delà de huit AU gardées, les moins récentes sont lâchées.
    for n in (10..).take(ma_engine::AU_CACHE_ENTRIES) {
        syntax_frame(&t, s, video, n);
    }
    assert_eq!(t.syntax_bytes(s, video, 3), not_loaded);
    let past = media(&t, s).source(video).unwrap().len();
    assert_eq!(t.syntax_bytes(s, video, past), not_loaded);
}

#[test]
fn emulation_bytes_are_reported_for_the_hex_view() {
    let t = engine_with_ffmpeg();
    let path = t.files.path().join("emulation.h264");
    std::fs::write(
        &path,
        avc::es(&[avc::sps(), avc::pps(), avc::slice_with_zeros()]),
    )
    .unwrap();
    let (s, video) = open_indexed(&t, &path);
    let f = syntax_frame(&t, s, video, 0);
    let bytes = t.syntax_bytes(s, video, 0).expect("octets");
    let want = access(&t, s, video).frame(0, &|| false).expect("arbre");
    let mut seen = 0;
    for u in &f.units {
        let engine = want
            .syntax
            .units
            .iter()
            .find(|w| w.offset == u.offset)
            .expect("même unité");
        assert_eq!(u.tree.emulation, engine.tree.emulation());
        for &p in &u.tree.emulation {
            assert_eq!(bytes[u.offset as usize + p as usize], 0x03);
            seen += 1;
        }
    }
    assert!(seen > 0, "aucun octet d'émulation");
}

#[test]
fn frame_data_carries_sequence_picture_and_grids() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("h264_1080i_mbaff"));
    let d = frame_data(&t, s, video, 0);
    let want = access(&t, s, video).data(0, &|| false).expect("données");
    let seq = d.sequence.as_ref().expect("séquence");
    assert_eq!((seq.width, seq.height), (1920, 1080));
    assert_eq!(want.pic.structure, PicStructure::Mbaff);
    assert_eq!(d.pic.structure, PicStructureName::Mbaff);
    assert_eq!(d.grids.len(), 1);
    assert_eq!(d.size, want.size);
    assert_eq!(d.poc, want.poc);
    assert_eq!(d.pic.slices, want.pic.slices);
    assert_eq!(d.entry.decode_idx, 0);
    assert_eq!(d.grids[0].slices.len(), want.grids[0].slices.len());
    assert_eq!(d.pic.nal_unit_name.as_deref(), want.pic.nal_unit_name);

    // Paire de champs fabriquée (PAFF 720 × 576) : une grille par champ.
    let units = vec![
        avc::sps_paff(45, 18),
        avc::pps(),
        avc::field_slice(true, 0, false, 0),
        avc::field_slice(true, 405, false, 0),
        avc::field_slice(false, 0, true, 1),
    ];
    let path = t.files.path().join("paff576.h264");
    std::fs::write(&path, avc::es(&units)).unwrap();
    let (s, video) = open_indexed(&t, &path);
    let d = frame_data(&t, s, video, 0);
    assert_eq!(d.pic.structure, PicStructureName::FieldPair);
    assert_eq!(d.grids.len(), 2);
    assert_eq!(d.grids[0].slices.len(), 2);
    assert_eq!(d.grids[0].structure, PicStructureName::TopField);
    assert_eq!(d.grids[1].structure, PicStructureName::BottomField);
}

/// DATA.PIC.01, question 14 (2026-12-20) : les paramètres présents de l'image 0 de `ts_ref` disent
/// la SEI préfixe de son AU (`FFmpeg` `trace_headers` : AUD, VPS, SPS, PPS, SEI préfixe, tranche),
/// comme les vignettes ; l'AUD n'en est pas.
#[test]
#[ma_trace::covers("DATA.PIC.01")]
fn frame_data_lists_the_sei_of_the_access_unit() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("ts_ref"));
    let d = frame_data(&t, s, video, 0);
    assert_eq!(
        d.pic.param_sets,
        [
            ParamSetName::Vps,
            ParamSetName::Sps,
            ParamSetName::Pps,
            ParamSetName::Sei
        ]
    );
}

/// Valeur du champ `name` d'une unité de `trace_headers`.
fn trace_value(u: &TraceUnit, name: &str) -> Option<i64> {
    u.fields.iter().find(|f| f.name == name).map(|f| f.value)
}

/// Bornes de tiles d'une image en CTB : colonnes, puis lignes.
type TileBounds = (Vec<u32>, Vec<u32>);

/// Bornes en CTB tirées des largeurs `<prefix>[i]` (moins 1) de `trace_headers`, la dernière
/// colonne (ou ligne) prenant le reste jusqu'à `total` (§6.5.1, `uniform_spacing_flag = 0`).
fn trace_bounds(pps: &TraceUnit, prefix: &str, count: i64, total: u32) -> Vec<u32> {
    let mut bd = vec![0_u32];
    for i in 0..count {
        let w = trace_value(pps, &format!("{prefix}[{i}]")).expect("largeur de tile");
        let last = *bd.last().expect("borne");
        bd.push(last + u32::try_from(w + 1).expect("largeur"));
    }
    bd.push(total);
    bd
}

/// IMG.GRID.01, ajout de la question 14 (2026-12-20) : sur `TILES_B_Cisco_1` (corpus public), les
/// frontières des tiles et le nombre de tranches de chaque image égalent ceux que lit `FFmpeg`
/// (`trace_headers`, source indépendante du moteur) : PPS (`column_width_minus1`,
/// `row_height_minus1`), SPS (taille d'image et de CTB) et en-têtes de segment de tranche de
/// chaque image (un nouveau segment indépendant = une tranche).
#[test]
#[ma_trace::covers("IMG.GRID.01")]
fn tiles_and_slices_of_tiles_b_cisco_match_trace_headers() {
    let path = public_file("TILES_B_Cisco_1");
    let trace = trace_headers(&path);
    // SPS : taille de l'image et du CTB.
    let sps = trace
        .iter()
        .find(|u| u.title == "Sequence Parameter Set")
        .expect("SPS");
    let ctb_log2 = 3
        + trace_value(sps, "log2_min_luma_coding_block_size_minus3").expect("taille de CU")
        + trace_value(sps, "log2_diff_max_min_luma_coding_block_size").expect("taille de CTB");
    let ctb = 1_u32 << ctb_log2;
    let width =
        u32::try_from(trace_value(sps, "pic_width_in_luma_samples").expect("largeur")).unwrap();
    let height =
        u32::try_from(trace_value(sps, "pic_height_in_luma_samples").expect("hauteur")).unwrap();
    let bounds = |pps: &TraceUnit| {
        assert_eq!(trace_value(pps, "tiles_enabled_flag"), Some(1));
        assert_eq!(trace_value(pps, "uniform_spacing_flag"), Some(0));
        let cols = trace_value(pps, "num_tile_columns_minus1").expect("colonnes");
        let rows = trace_value(pps, "num_tile_rows_minus1").expect("lignes");
        (
            trace_bounds(pps, "column_width_minus1", cols, width.div_ceil(ctb)),
            trace_bounds(pps, "row_height_minus1", rows, height.div_ceil(ctb)),
        )
    };
    // Par image, en ordre de décodage : bornes des tiles du PPS en vigueur (le dernier lu de
    // l'identifiant cité par sa 1re tranche ; le flux change de PPS d'une image à l'autre) et
    // nombre de tranches (un segment indépendant ouvre une tranche,
    // `first_slice_segment_in_pic_flag` une image).
    let mut ppss: std::collections::HashMap<i64, &TraceUnit> = std::collections::HashMap::new();
    let mut pictures: Vec<(TileBounds, u32)> = Vec::new();
    for u in &trace {
        if u.title == "Picture Parameter Set" {
            ppss.insert(
                trace_value(u, "pps_pic_parameter_set_id").expect("id du PPS"),
                u,
            );
        } else if u.title == "Slice Segment Header" {
            if trace_value(u, "first_slice_segment_in_pic_flag") == Some(1) {
                let id = trace_value(u, "slice_pic_parameter_set_id").expect("PPS cité");
                pictures.push((bounds(ppss[&id]), 0));
            }
            if trace_value(u, "dependent_slice_segment_flag") != Some(1) {
                pictures.last_mut().expect("segment avant la 1re image").1 += 1;
            }
        }
    }
    assert!(
        pictures
            .iter()
            .all(|((c, r), _)| (c.len(), r.len()) == (6, 6)),
        "5 × 5 tiles"
    );
    assert!(
        pictures.iter().any(|(_, n)| *n > 1),
        "plusieurs tranches attendues"
    );
    // Le découpage change dans le flux : la comparaison image par image a du sens.
    assert!(
        pictures.iter().any(|(b, _)| *b != pictures[0].0),
        "découpage constant"
    );

    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &path);
    let frames = media(&t, s).source(video).unwrap().len();
    assert_eq!(
        usize::try_from(frames).unwrap(),
        pictures.len(),
        "nombre d'images"
    );
    for (n, ((col_bd, row_bd), want)) in pictures.iter().enumerate() {
        let d = frame_data(&t, s, video, u32::try_from(n).unwrap());
        let tiles = d.tiles.as_ref().expect("grille des tiles");
        assert_eq!(u32::from(tiles.ctb_size), ctb, "image {n} : CTB");
        assert_eq!(&tiles.col_bd, col_bd, "image {n} : colonnes");
        assert_eq!(&tiles.row_bd, row_bd, "image {n} : lignes");
        assert_eq!(d.pic.slices, *want, "image {n} : tranches");
        assert_eq!(d.grids.len(), 1);
        let got = u32::try_from(d.grids[0].slices.len()).unwrap();
        assert_eq!(got, *want, "image {n} : tranches de la grille");
    }
}

#[test]
fn seq_stats_is_deferred_while_the_query_lane_is_busy() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("es_h264"));
    let frames = media(&t, s).source(video).unwrap().len();
    // Fréquence d'images pas encore cherchée : la 1re demande lit des jeux sur la voie occupée.
    let busy = hold_query_lane(&t, s, 1_000);
    let started = Instant::now();
    let reply = t.seq_stats(s, video).expect("statistiques");
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "{:?}",
        started.elapsed()
    );
    let Reply::Deferred { session, job } = reply else {
        panic!("réponse non différée : {reply:?}");
    };
    assert_eq!(session, s);
    busy.join().expect("fil").expect("attente sur la voie");
    let stats = match job_value(&t, s, job).expect("résultat différé") {
        JobResult::SeqStats { value } => value,
        other => panic!("résultat d'une autre requête : {other:?}"),
    };
    assert_eq!((stats.video, stats.published), (video, frames));
    // Fréquence fixée : la suite répond dans le budget.
    let again = t.seq_stats(s, video).expect("statistiques");
    assert!(matches!(again, Reply::Ready { value, .. } if value == stats));
}

#[test]
fn alignment_lists_the_units_of_other_tracks() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("ts_tracks"));
    let m = media(&t, s);
    let frames = m.source(video).unwrap().len();
    let mut seen = 0;
    for pres in [0, frames / 2, frames - 1] {
        let got = alignment(&t, s, video, pres);
        let want = m.alignment(video, pres).expect("alignement");
        assert_eq!((got.video, got.pres_idx), (video, pres));
        assert_eq!(got.order, PtsOrderName::Presentation);
        assert_eq!((got.time, got.duration), (want.time, want.duration));
        assert_eq!(got.captions, want.captions);
        assert_eq!(got.tracks.len(), want.tracks.len());
        for (track, expected) in got.tracks.iter().zip(&want.tracks) {
            assert_eq!(
                (track.pid, track.unplaced),
                (expected.pid, expected.unplaced)
            );
            let units: Vec<_> = track
                .units
                .iter()
                .map(|u| (u.pid, u.unit_idx, u.offset, u.size, u.time, u.duration))
                .collect();
            let wanted: Vec<_> = expected
                .units
                .iter()
                .map(|u| (u.pid, u.seq, u.offset, u.size, u.time, u.duration))
                .collect();
            assert_eq!(units, wanted);
            seen += units.len();
        }
    }
    assert!(seen > 0, "aucune unité rattachée");

    let (s, video) = open_indexed(&t, &corpus_file("es_h264"));
    let a = alignment(&t, s, video, 0);
    assert_eq!(a.tracks, []);
    assert_eq!(a.order, PtsOrderName::Decode);
}

/// M8-0, Tâche 9 : toute vidéo d'un programme est alignée dans son propre repère. L'alignement
/// d'une image de la vidéo 0x110 de `ts_two_videos` (cadence, décalage et rupture propres) n'est
/// jamais refusé comme « vidéo secondaire » ni « sans image de référence » ; près de la rupture,
/// une image n'a simplement aucune unité (portion ambiguë).
#[test]
#[ma_trace::covers("DATA.ALIGN.01")]
fn alignment_of_secondary_video_is_never_refused() {
    let t = engine_with_ffmpeg();
    let (s, _) = open_indexed(&t, &corpus_file("ts_two_videos"));
    let mut seen = 0;
    let picks = (0..1000).step_by(37).chain(515..535).chain([999]);
    for pres in picks {
        match t.alignment(s, 0x110, pres) {
            Ok(reply) => {
                let a = value(&t, s, reply, JobResult::into_alignment);
                assert_eq!((a.video, a.pres_idx), (0x110, pres));
                seen += 1;
            }
            Err(ApiError::Unsupported { reason }) => {
                panic!("image {pres} refusée : {reason:?}");
            }
            Err(e) => panic!("image {pres} : {e:?}"),
        }
    }
    assert!(seen > 30, "{seen}");
}

/// Chaînes du JSON, avec la clé qui les porte. Sont mis à part les valeurs d'un paramètre
/// `Text` (clause d'une règle) et les noms normatifs (`InterpView::Name`, `nal_unit_name`) :
/// textes de la norme, non traduits, qui peuvent avoir des espaces (« IDR slice », « Main 10 »).
fn strings(
    v: &serde_json::Value,
    key: &str,
    out: &mut Vec<(String, String)>,
    normative: &mut Vec<String>,
) {
    match v {
        serde_json::Value::String(s) if key == "nal_unit_name" => normative.push(s.clone()),
        serde_json::Value::String(s) => out.push((key.to_owned(), s.clone())),
        serde_json::Value::Array(a) => a.iter().for_each(|x| strings(x, key, out, normative)),
        serde_json::Value::Object(o) => match o.get("type").and_then(|t| t.as_str()) {
            Some("text") => {}
            Some("name") if o.len() == 2 => {
                normative.extend(o.get("name").and_then(|n| n.as_str()).map(str::to_owned));
            }
            _ => o.iter().for_each(|(k, x)| strings(x, k, out, normative)),
        },
        _ => {}
    }
}

#[test]
fn syntax_replies_have_no_text() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("es_h264"));
    let f = syntax_frame(&t, s, video, 0);
    let d = frame_data(&t, s, video, 0);
    let (mut found, mut normative) = (Vec::new(), Vec::new());
    for json in [serde_json::to_value(&f), serde_json::to_value(&d)] {
        strings(&json.unwrap(), "", &mut found, &mut normative);
    }
    assert_ne!(found, []);
    // Noms normatifs : une ligne, non vide (texte de la norme, jamais une phrase du moteur).
    assert_ne!(normative, Vec::<String>::new());
    for name in normative {
        assert!(
            !name.is_empty() && !name.chars().any(char::is_control),
            "nom normatif : {name:?}"
        );
    }
    // Liste fermée : noms d'éléments de norme, identifiants de message, noms de variantes ;
    // aucun n'a d'espace.
    for (key, value) in found {
        assert!(is_token(&value), "texte sous « {key} » : {value}");
        if key == "id" {
            assert!(
                value
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "identifiant de message : {value}"
            );
        }
    }
}

/// Chaîne non vide, sans espace ni caractère de contrôle.
fn is_token(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Identifiant de piste sur 32 bits (`track_ID` d'un MP4) : un `UnitView` de piste 70 000 se
/// sérialise avec `"pid": 70000`, sans troncature.
#[test]
#[ma_trace::covers("MP4.TRACKID.01")]
fn unit_view_track_above_u16() {
    let u = ma_engine::api::UnitView {
        pid: 70_000,
        unit_idx: 3,
        offset: 4096,
        size: 768,
        kind: ma_engine::api::UnitKindName::AudioFrame,
        time_kind: ma_engine::api::TimeKindName::Pts,
        pts33: Some(126_000),
        raw_time: None,
        duration: Some(1024),
        time: Some(0),
        seg: Some(0),
        seg_hint: 0,
        damaged: false,
    };
    let json = serde_json::to_value(u).unwrap();
    assert_eq!(json["pid"], serde_json::json!(70_000));
    let back: ma_engine::api::UnitView = serde_json::from_value(json).unwrap();
    assert_eq!(back, u);
}

/// MP4 construit à partir de `es_h264` (longueurs sur 4 octets, jeux dans `avcC` seulement) :
/// à l'image 0, les jeux insérés devant l'IDR ont leurs nœuds marqués `inserted`, dans les jeux
/// en vigueur (offset : boîte `avcC`) comme dans les unités de l'image ; l'en-tête de tranche,
/// lu dans l'échantillon, ne l'est pas. Une image sans jeux insérés n'a aucun nœud d'unité
/// marqué.
#[ma_trace::covers("MP4.DEMUX.01")]
#[test]
fn inserted_param_sets_marked() {
    use ma_testkit::bmff::{Layout, Mp4Spec, SampleEntrySpec, TrackSpec, build, es_samples};
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, ma_core::Codec::H264, 4, 3600);
    let bytes = build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Avc {
                config,
                width: 1280,
                height: 720,
            }],
            samples,
            edits: Vec::new(),
            length_size: 4,
        }],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    });
    let avcc = bytes.windows(4).position(|w| w == b"avcC").unwrap() as u64 - 4;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("es_h264.mp4");
    std::fs::write(&path, &bytes).unwrap();
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &path);
    let f = syntax_frame(&t, s, video, 0);
    let kinds: Vec<_> = f.active.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [ParamSetName::Sps, ParamSetName::Pps]);
    for a in &f.active {
        assert_eq!(a.offset, avcc, "{:?}", a.kind);
        for u in &a.trees {
            assert!(u.offset.is_some(), "{:?} situé dans l'AU", a.kind);
            assert!(
                u.tree.nodes.iter().all(|n| n.inserted == Some(true)),
                "{:?}",
                a.kind
            );
        }
    }
    // Unités de l'image : AUD, SPS, PPS (insérés), SEI, IDR.
    let types: Vec<u8> = f.units.iter().map(|u| u.unit_type).collect();
    assert_eq!(types[..3], [9, 7, 8]);
    for u in &f.units {
        let marked = matches!(u.unit_type, 7 | 8);
        assert!(
            u.tree
                .nodes
                .iter()
                .all(|n| n.inserted == marked.then_some(true)),
            "unité de type {}",
            u.unit_type
        );
    }
    let slice = f.units.iter().find(|u| u.unit_type == 5).unwrap();
    assert!(find(&slice.tree.nodes, "first_mb_in_slice").is_some());
    // Image 1 : aucune unité insérée ; ses jeux en vigueur restent ceux de `avcC`.
    let g = syntax_frame(&t, s, video, 1);
    assert!(
        g.units
            .iter()
            .all(|u| u.tree.nodes.iter().all(|n| n.inserted.is_none()))
    );
    assert!(g.active.iter().all(|a| a.offset == avcc));
}

/// MP4 construit : vidéo `es_h264` de `track_ID` `video`, piste AAC de `track_ID` `audio`.
fn video_audio_mp4(video: u32, audio: u32) -> Vec<u8> {
    use ma_testkit::bmff::{
        Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, aac_esds, build, es_samples,
    };
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, ma_core::Codec::H264, 4, 3600);
    let frames = samples.len();
    build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks: vec![
            TrackSpec {
                track_id: video,
                handler: *b"vide",
                timescale: 90_000,
                language: *b"und",
                entries: vec![SampleEntrySpec::Avc {
                    config,
                    width: 1280,
                    height: 720,
                }],
                samples,
                edits: Vec::new(),
                length_size: 4,
            },
            TrackSpec {
                track_id: audio,
                handler: *b"soun",
                timescale: 48_000,
                language: *b"und",
                entries: vec![SampleEntrySpec::Mp4a {
                    esds: aac_esds(&[0x11, 0x90]),
                    rate: 48_000,
                    channels: 2,
                    qt_version: 0,
                }],
                samples: vec![
                    SampleSpec {
                        data: vec![0; 8],
                        duration: 1024,
                        cts: 0,
                        sync: true,
                        entry: 1,
                    };
                    frames * 2 + 4
                ],
                edits: Vec::new(),
                length_size: 0,
            },
        ],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

/// Tâche 1 → 9 : `track_ID` au-delà de 16 bits de bout en bout par le moteur : vidéo 70 001
/// montrée, jeux en vigueur situés dans l'AU (`syntax::offsets`), alignement de la vidéo 70 001
/// rendant les trames AAC de la piste 70 000 (aucune piste 4 464 ni 4 465).
#[ma_trace::covers("MP4.TRACKID.01")]
#[ma_trace::covers("MP4.ALIGN.01")]
#[test]
fn mp4_track_ids_above_u16_through_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big_ids.mp4");
    std::fs::write(&path, video_audio_mp4(70_001, 70_000)).unwrap();
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &path);
    assert_eq!(video, 70_001);
    let f = syntax_frame(&t, s, video, 0);
    assert_ne!(f.active.len(), 0);
    for a in &f.active {
        assert!(a.offset_known, "{:?}", a.kind);
        assert!(a.trees.iter().all(|u| u.offset.is_some()), "{:?}", a.kind);
    }
    let al = alignment(&t, s, video, 5);
    assert_eq!(al.video, 70_001);
    let pids: Vec<u32> = al.tracks.iter().map(|x| x.pid).collect();
    assert_eq!(pids, [70_000]);
    let tu = &al.tracks[0];
    assert_ne!(tu.units.len(), 0);
    for u in &tu.units {
        assert_eq!(u.pid, 70_000);
        assert_eq!(u.pts33, None);
        assert!(u.raw_time.is_some());
    }
}

/// Point d'attention 4 : un `.m4a` (audio seul) s'ouvre dans le moteur (ni `NeedsFormat` ni
/// `NoVideo`) : session `Ready`, aucune piste montrée, indexation menée au bout.
#[test]
fn audio_only_m4a_opens_ready() {
    use ma_testkit::bmff::{
        Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, aac_esds, build,
    };
    let bytes = build(&Mp4Spec {
        ftyp: Some((*b"M4A ", vec![*b"M4A ", *b"isom"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"soun",
            timescale: 48_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Mp4a {
                esds: aac_esds(&[0x11, 0x90]),
                rate: 48_000,
                channels: 2,
                qt_version: 0,
            }],
            samples: vec![
                SampleSpec {
                    data: vec![0; 8],
                    duration: 1024,
                    cts: 0,
                    sync: true,
                    entry: 1,
                };
                200
            ],
            edits: Vec::new(),
            length_size: 0,
        }],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audio.m4a");
    std::fs::write(&path, bytes).unwrap();
    let t = engine_with_ffmpeg();
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    let file = t.session().file.expect("fichier ouvert");
    assert_eq!(file.video, None);
    let m = media(&t, s);
    assert_eq!(m.videos().len(), 0);
    assert_eq!(m.store().units(1, 0..u64::MAX).unwrap().len(), 200);
}
