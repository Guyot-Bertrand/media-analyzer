//! TS à débit variable (M8a, Tâche 9 ; RPT.ARRIVAL.02) : `bars_vbr`, la mire de M7 multiplexée
//! sans `-muxrate`. L'image I sans perte pèse environ 75 fois une P (297 paquets entre les PCR
//! 422 et 719, à 40 ms l'un de l'autre), plus de 2 s de flux au débit médian : l'arrivée
//! extrapolée ne doit pas en faire un retard de PAT (1.3), de PMT (1.5) ni de PTS (2.5). Le flux
//! reste conforme en temps des PCR, sauf une 2.3a vraie (PCR 3 et 301 à 80 ms) ; un flux à débit
//! variable avance moins que prévu sans rupture de PCR : une seule époque.

use std::sync::Arc;
use std::time::Duration;

use ma_core::{Discontinuities, Family};
use ma_io::ReadAt;
use ma_io::testing::MemSource;
use ma_store::{MessageFilter, PageFrom, Store, StoreOptions, StoredMessage, Workspace};
use ma_testkit::corpus_file;
use ma_tr101290::{AnalysisOptions, Launch, TransportAnalysis};
use ma_ts::{IndexOptions, PacketFormat, TsIndex, spawn_index_observed};

/// Borne des attentes de fin (jamais atteinte sur une machine saine).
const IDLE: Duration = Duration::from_secs(120);
/// Programme de la mire (`FFmpeg` : programme 1).
const PROGRAM: u16 = 1;

/// Messages TR 101 290 de l'analyse.
fn tr_messages(store: &Store) -> Vec<StoredMessage> {
    let f = MessageFilter {
        families: vec![Family::Tr101290],
        ..MessageFilter::default()
    };
    let mut out = Vec::new();
    let mut from = PageFrom::Start;
    loop {
        let page = store.messages(&f, from, 1_000).unwrap();
        let Some(last) = page.last() else { break };
        from = PageFrom::After(last.seq);
        out.extend(page);
    }
    out
}

/// Indexation de `bars_vbr` avec l'analyse TR 101 290 greffée : index et messages.
fn analyse() -> (Arc<TsIndex>, Vec<StoredMessage>) {
    let data = std::fs::read(corpus_file("bars_vbr")).unwrap();
    let src: Arc<dyn ReadAt> = Arc::new(MemSource::new(data));
    let len = src.len();
    let store = Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap();
    let disc = Discontinuities::new(Vec::new());
    let (ta, observers) = TransportAnalysis::prepare(
        Arc::clone(&store),
        PacketFormat::Ts188,
        0,
        len,
        AnalysisOptions {
            tr: Launch::WithIndex,
            bitrate: Launch::OnDemand,
            discontinuities: Arc::clone(&disc),
            ..AnalysisOptions::default()
        },
    )
    .unwrap();
    let index = Arc::new(TsIndex::new(PacketFormat::Ts188, len, Arc::clone(&store)));
    let handle = spawn_index_observed(
        Arc::clone(&src),
        0,
        Arc::clone(&index),
        IndexOptions {
            discontinuities: disc,
            ..IndexOptions::default()
        },
        Box::new(store.message_sink()),
        observers,
    );
    ta.attach(Arc::clone(&index), src);
    handle.join().unwrap();
    assert!(ta.wait_idle(IDLE), "analyse non terminée");
    (index, tr_messages(&store))
}

#[ma_trace::covers("RPT.ARRIVAL.02")]
#[test]
fn bars_vbr_no_false_arrival_errors() {
    let (_index, msgs) = analyse();
    // 1.3, 1.5 et 2.5 : aucune occurrence.
    for id in ["tr-pat-interval", "tr-pmt-interval", "tr-pts-repetition"] {
        let found: Vec<_> = msgs.iter().filter(|m| m.id == id).collect();
        assert!(found.is_empty(), "{id} : {found:?}");
    }
    // La 2.3a vraie (PCR 3 et 301 à 80 ms, report de M7) reste levée.
    assert!(
        msgs.iter().any(|m| m.id == "tr-pcr-repetition"),
        "2.3a absente : {msgs:?}"
    );
}

#[test]
fn bars_vbr_single_epoch() {
    let (index, _msgs) = analyse();
    let epochs = index.epochs(PROGRAM);
    assert_eq!(epochs.len(), 1, "{epochs:?}");
}
