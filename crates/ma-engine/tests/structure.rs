//! Arbre de structure et état agrégé de chaque nœud (STRUCT.TREE.07).

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{TestEngine, WAIT, engine_with_ffmpeg, engine_with_hooks, wait_index, wait_state};
use ma_core::{Indicator, IndicatorState};
use ma_engine::TestHooks;
use ma_engine::api::{
    ApiError, CodecName, Event, JobResult, NodeKind, NodeState, NotReadyReason, Reply, SessionId,
    SessionState, StreamAnalysisName, Structure, StructureNode,
};
use ma_store::{ReadLane, RunKind, TrBatch, TrStateRow};
use ma_testkit::{corpus_file, manifest};
use ma_tr101290::TrConfig;

/// Ouvre `path` et attend `Ready`.
fn open(t: &TestEngine, path: &Path) -> SessionId {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    s
}

/// Arbre de `s`, en prenant le résultat d'une réponse différée.
fn structure(t: &TestEngine, s: SessionId) -> Structure {
    match t.structure(s).expect("structure") {
        Reply::Ready { session, value } => {
            assert_eq!(session, s);
            value
        }
        Reply::Deferred { session, job } => {
            assert_eq!(session, s);
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(s, job) {
                    Err(ApiError::NotReady {
                        reason: NotReadyReason::JobRunning,
                    }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(a) => match a.value {
                        JobResult::Structure { value } => return value,
                        other => panic!("résultat d'une autre requête : {other:?}"),
                    },
                    Err(e) => panic!("résultat différé : {e:?}"),
                }
            }
        }
    }
}

fn nodes(n: &StructureNode) -> Vec<&StructureNode> {
    let mut out = vec![n];
    for c in &n.children {
        out.extend(nodes(c));
    }
    out
}

fn find<'a>(tree: &'a Structure, id: &str) -> &'a StructureNode {
    nodes(&tree.root)
        .into_iter()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("nœud {id} absent : {tree:#?}"))
}

/// Programme qui porte le nœud `id`.
fn program_of<'a>(tree: &'a Structure, id: &str) -> &'a StructureNode {
    tree.root
        .children
        .iter()
        .find(|p| p.children.iter().any(|c| c.id == id))
        .unwrap_or_else(|| panic!("aucun programme ne porte {id}"))
}

fn programs(tree: &Structure) -> Vec<&StructureNode> {
    tree.root
        .children
        .iter()
        .filter(|n| matches!(n.kind, NodeKind::Program { .. }))
        .collect()
}

fn stream_pid(n: &StructureNode) -> u16 {
    match n.kind {
        NodeKind::Stream { pid, .. } => pid,
        _ => panic!("{} n'est pas un flux", n.id),
    }
}

#[test]
#[ma_trace::covers("STRUCT.TREE.07")]
fn continuity_errors_light_the_stream_its_program_and_the_root() {
    let t = engine_with_ffmpeg();
    let s = open(&t, &corpus_file("tr_cc"));
    wait_index(&t, &t.rx);
    let media = t.test_media(s).expect("média");
    let transport = media.transport().expect("analyse de transport");
    transport
        .analyze(&[RunKind::Tr], TrConfig::default())
        .expect("analyse TR lancée");
    assert!(transport.wait_idle(WAIT), "analyse TR non finie");
    media.store().flush().expect("validation");

    let expected = manifest("tr_cc")
        .expect()
        .iter()
        .filter(|e| e.ind == "1.4" && e.pid == Some(0x101))
        .count();
    let tree = structure(&t, s);
    let stream = find(&tree, "pid:257");
    assert_eq!(stream.state, NodeState::Error);
    assert_eq!(stream.errors, u64::try_from(expected).unwrap());
    // Le flux voisin ne compte que les siens : aucune erreur de 0x101 ne s'y ajoute.
    let sibling = manifest("tr_cc")
        .expect()
        .iter()
        .filter(|e| e.ind == "1.4" && e.pid == Some(0x100))
        .count();
    assert_eq!(
        find(&tree, "pid:256").errors,
        u64::try_from(sibling).unwrap()
    );
    let program = program_of(&tree, "pid:257");
    assert_eq!(program.state, NodeState::Error);
    assert_eq!(tree.root.state, NodeState::Error);
    // Les deux flux du programme 1 ont des messages (0x100 : paquet retiré à 12 s) : le flux sans
    // message est pris dans un autre programme.
    let quiet = nodes(&tree.root)
        .into_iter()
        .find(|n| matches!(n.kind, NodeKind::Stream { .. }) && n.errors + n.warnings == 0)
        .unwrap_or_else(|| panic!("aucun flux sans message dans {tree:#?}"));
    assert_eq!(quiet.state, NodeState::Ok, "{}", quiet.id);
    assert_eq!(program_of(&tree, &quiet.id).state, NodeState::Ok);
}

#[test]
#[ma_trace::covers("STRUCT.TREE.07")]
fn clean_stream_is_ok() {
    let t = engine_with_ffmpeg();
    let s = open(&t, &corpus_file("ts_ref"));
    wait_index(&t, &t.rx);
    let tree = structure(&t, s);
    for n in nodes(&tree.root) {
        assert_eq!((n.id.as_str(), n.state), (n.id.as_str(), NodeState::Ok));
        assert_eq!((n.id.as_str(), n.errors), (n.id.as_str(), 0));
    }
}

#[test]
fn nodes_are_pending_until_the_index_ends() {
    // Validations retardées : l'index n'est complet qu'une fois sa dernière validation publiée.
    let t = engine_with_hooks(TestHooks {
        store_options: Some(std::sync::Arc::new(|o: &mut ma_store::StoreOptions| {
            o.commit_delay = Duration::from_secs(1);
        })),
        ..TestHooks::default()
    });
    let s = open(&t, &corpus_file("ts_ref"));
    let indexing = |t: &TestEngine| !t.session().file.expect("fichier").index.complete;
    assert!(indexing(&t), "index déjà complet");
    let tree = structure(&t, s);
    assert!(indexing(&t), "index complet pendant la requête");
    let stream = find(&tree, "pid:256");
    assert_eq!((stream.errors, stream.warnings), (0, 0));
    assert_eq!(stream.state, NodeState::Pending);
    wait_index(&t, &t.rx);
    assert_eq!(find(&structure(&t, s), "pid:256").state, NodeState::Ok);
}

#[test]
fn tree_follows_the_mux() {
    let t = engine_with_ffmpeg();
    let s = open(&t, &corpus_file("mpts_3prog"));
    wait_index(&t, &t.rx);
    let tree = structure(&t, s);
    let progs = programs(&tree);
    assert_eq!(progs.len(), 3, "{tree:#?}");
    for p in progs {
        assert!(!p.children.is_empty(), "{} sans flux", p.id);
        let videos: Vec<_> = p
            .children
            .iter()
            .filter_map(|c| match c.kind {
                NodeKind::Stream {
                    pid,
                    analyzed: true,
                    video,
                    ..
                } => Some((pid, video)),
                _ => None,
            })
            .collect();
        assert_eq!(videos.len(), 1, "{}", p.id);
        let (pid, video) = videos[0];
        assert_eq!(video, Some(u32::from(pid)));
    }

    let s = open(&t, &corpus_file("es_h264"));
    wait_index(&t, &t.rx);
    let tree = structure(&t, s);
    assert_eq!(tree.root.id, "video:0");
    assert_eq!(
        tree.root.kind,
        NodeKind::RawEs {
            codec: CodecName::H264,
            video: 0,
        }
    );
}

/// Analyse annoncée de chaque flux (STRUCT.TREE.04) : vidéo indexée, audio découpé en trames,
/// transport seul pour les sous-titres, le SCTE-35 et les flux non pris en charge (VC-1, AC-4) de
/// `ts_unsupported` (dérivé de `ts_ref`, manifeste).
#[test]
fn streams_say_what_the_engine_analyses() {
    let t = engine_with_ffmpeg();
    let s = open(&t, &corpus_file("ts_unsupported"));
    wait_index(&t, &t.rx);
    let tree = structure(&t, s);
    let analysis: Vec<(u16, StreamAnalysisName)> = nodes(&tree.root)
        .into_iter()
        .filter_map(|n| match n.kind {
            NodeKind::Stream { pid, analysis, .. } => Some((pid, analysis)),
            _ => None,
        })
        .collect();
    assert_eq!(
        analysis,
        vec![
            (0x0100, StreamAnalysisName::Indexed),
            (0x0101, StreamAnalysisName::Frames),
            (0x0102, StreamAnalysisName::Frames),
            (0x0103, StreamAnalysisName::Transport),
            (0x01F4, StreamAnalysisName::Transport),
            (0x0104, StreamAnalysisName::Transport),
            (0x0105, StreamAnalysisName::Transport),
        ],
        "{tree:#?}"
    );
    // MPEG audio de tr_cc : découpé en trames.
    let s = open(&t, &corpus_file("tr_cc"));
    wait_index(&t, &t.rx);
    let tree = structure(&t, s);
    assert!(
        matches!(
            find(&tree, "pid:513").kind,
            NodeKind::Stream {
                analysis: StreamAnalysisName::Frames,
                ..
            }
        ),
        "{tree:#?}"
    );
}

/// Dernier compteur de continuité du PID `pid` (paquets de 188 octets).
fn last_cc(ts: &[u8], pid: u16) -> u8 {
    ts.as_chunks::<188>()
        .0
        .iter()
        .rev()
        .find(|p| p[0] == 0x47 && (u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])) == pid)
        .map(|p| p[3] & 0x0F)
        .expect("PID présent")
}

/// Paquet SDT « actual » de version `version` sans aucun service.
fn empty_sdt(version: u8, cc: u8) -> Vec<u8> {
    let mut section = vec![
        0x42,
        0xF0,
        12, // section_length : 9 octets d'en-tête et de corps, 4 de CRC
        0x00,
        0x01, // transport_stream_id
        0xC1 | (version << 1),
        0x00,
        0x00, // section_number, last_section_number
        0xFF,
        0x01, // original_network_id
        0xFF,
    ];
    let crc = ma_ts::crc32_mpeg2(&section);
    section.extend_from_slice(&crc.to_be_bytes());
    let mut p = vec![0x47, 0x40, 0x11, 0x10 | (cc & 0x0F), 0x00];
    p.extend_from_slice(&section);
    p.resize(188, 0xFF);
    p
}

/// Lit les événements jusqu'à avoir reçu, dans n'importe quel ordre, la fin de l'indexation de
/// `s` et le `StructureChanged` de la génération finale de son arbre (une valeur fusionnée peut
/// être rendue après son intervalle, donc après la fin) ; rend les générations reçues pour `s`.
fn index_with_structure_events(t: &TestEngine, s: SessionId) -> Vec<u32> {
    let deadline = Instant::now() + WAIT;
    let mut generations = Vec::new();
    let mut last = None;
    loop {
        if let Some(g) = last
            && generations.contains(&g)
        {
            return generations;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        match t.rx.recv_timeout(left) {
            Some(Event::StructureChanged {
                session,
                generation,
            }) if session == s => generations.push(generation),
            Some(Event::IndexProgress { session, index, .. }) if session == s && index.complete => {
                last = Some(structure(t, s).generation);
            }
            Some(_) => {}
            None => panic!(
                "indexation de {s:?} non finie ou structure finale non signalée en {WAIT:?} \
                 (générations {generations:?}, finale {last:?})"
            ),
        }
    }
}

fn service(tree: &Structure) -> Option<String> {
    match &programs(tree)[0].kind {
        NodeKind::Program { service_name, .. } => service_name.clone(),
        _ => unreachable!(),
    }
}

#[test]
fn service_removed_from_the_sdt_leaves_the_tree() {
    let t = engine_with_ffmpeg();
    let src = corpus_file("ts_ref");
    let s = open(&t, &src);
    wait_index(&t, &t.rx);
    let before = structure(&t, s);
    assert!(
        service(&before).is_some(),
        "ts_ref sans service : {before:#?}"
    );

    let mut bytes = std::fs::read(&src).expect("lecture de ts_ref");
    let cc = last_cc(&bytes, 0x11);
    // Version 30 : FFmpeg écrit ses tables en version 0.
    bytes.extend(empty_sdt(30, cc.wrapping_add(1)));
    let path: PathBuf = t.files.path().join("sdt_removed.ts");
    std::fs::write(&path, &bytes).expect("écriture");
    let s = open(&t, &path);
    let seen = index_with_structure_events(&t, s);
    let tree = structure(&t, s);
    assert_eq!(service(&tree), None, "{tree:#?}");
    // Plus aucun service : le nœud `sdt` (rien à signaler sur 0x11) quitte l'arbre.
    assert!(nodes(&tree.root).iter().all(|n| n.id != "sdt"), "{tree:#?}");
    assert!(
        seen.contains(&tree.generation),
        "{seen:?} / {}",
        tree.generation
    );
}

/// Couvre aussi STRUCT.TREE.07 (question 14, 2026-12-20) : un avertissement seul fait passer le
/// flux, son programme et la racine à l'avertissement ; l'erreur rattachée à une clé périmée ne
/// compte pas.
#[test]
#[ma_trace::covers("STRUCT.TREE.07")]
fn stale_state_keys_are_filtered() {
    let t = engine_with_ffmpeg();
    let s = open(&t, &corpus_file("mpts_3prog"));
    wait_index(&t, &t.rx);
    let tree = structure(&t, s);
    let progs = programs(&tree);
    let number = |p: &StructureNode| match p.kind {
        NodeKind::Program {
            program: number, ..
        } => number,
        _ => unreachable!(),
    };
    let (one, two) = (progs[0], progs[1]);
    // PID du programme 2, absent du programme 1 : une ligne qui le rattache au programme 1 est
    // une clé périmée (le PID est « passé » au programme 2).
    let moved = two
        .children
        .iter()
        .map(stream_pid)
        .find(|pid| one.children.iter().all(|c| stream_pid(c) != *pid))
        .expect("PID propre au programme 2");
    let media = t.test_media(s).expect("média");
    let store = media.store();
    let run = store
        .begin_run(RunKind::Tr, String::new(), 0)
        .expect("analyse TR");
    let row = |program, state| TrStateRow {
        indicator: Indicator::ALL[0],
        pid: Some(moved),
        program: Some(program),
        state,
        checks: 1,
        mean_bps: None,
    };
    store
        .put_tr(
            run,
            TrBatch {
                states: vec![
                    row(number(one), IndicatorState::Error),
                    row(number(two), IndicatorState::Warning),
                ],
                ..TrBatch::default()
            },
        )
        .expect("états TR");
    store.flush().expect("validation");

    let tree = structure(&t, s);
    assert_eq!(find(&tree, &one.id).state, NodeState::Ok);
    assert_eq!(find(&tree, &two.id).state, NodeState::Warning);
    assert_eq!(
        find(&tree, &format!("pid:{moved}")).state,
        NodeState::Warning
    );
    assert_eq!(tree.root.state, NodeState::Warning);
}

#[test]
fn structure_reply_names_its_session() {
    let t = engine_with_ffmpeg();
    let s = open(&t, &corpus_file("ts_ref"));
    wait_index(&t, &t.rx);
    assert!(matches!(
        t.structure(s),
        Ok(Reply::Ready { session, .. }) if session == s
    ));

    // La voie « requêtes » occupée : la requête dépasse son budget.
    // Poignée de main : `lane_reads` n'avance qu'une fois le verrou de la voie pris.
    let store = std::sync::Arc::clone(t.test_media(s).expect("média").store());
    let reads = store.lane_reads(ReadLane::Query);
    let holder = std::sync::Arc::clone(&store);
    let busy = std::thread::spawn(move || holder.sleep_on(ReadLane::Query, 400));
    let deadline = Instant::now() + WAIT;
    while store.lane_reads(ReadLane::Query) == reads {
        assert!(Instant::now() < deadline, "voie jamais prise");
        std::thread::yield_now();
    }
    let reply = t.structure(s).expect("structure");
    let Reply::Deferred { session, job } = reply else {
        panic!("réponse non différée : {reply:?}");
    };
    assert_eq!(session, s);
    busy.join().expect("fil").expect("attente sur la voie");
    let deadline = Instant::now() + WAIT;
    let answer = loop {
        match t.job_result(s, job) {
            Err(ApiError::NotReady { .. }) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            other => break other.expect("résultat différé"),
        }
    };
    assert_eq!(answer.session, s);
    assert!(matches!(answer.value, JobResult::Structure { .. }));
}

/// Chaînes du JSON, avec la clé qui les porte.
fn strings(v: &serde_json::Value, key: &str, out: &mut Vec<(String, String)>) {
    match v {
        serde_json::Value::String(s) => out.push((key.to_owned(), s.clone())),
        serde_json::Value::Array(a) => a.iter().for_each(|x| strings(x, key, out)),
        serde_json::Value::Object(o) => o.iter().for_each(|(k, x)| strings(x, k, out)),
        _ => {}
    }
}

#[test]
fn structure_has_no_text() {
    let t = engine_with_ffmpeg();
    let s = open(&t, &corpus_file("mpts_3prog"));
    wait_index(&t, &t.rx);
    let reply = t.structure(s).expect("structure");
    let json = serde_json::to_value(&reply).expect("JSON");
    let mut found = Vec::new();
    strings(&json, "", &mut found);
    let variant = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    for (key, value) in found {
        match key.as_str() {
            "id" | "service_name" | "provider" => {}
            _ => assert!(variant(&value), "texte sous « {key} » : {value}"),
        }
    }
}
