//! Discontinuités déclarées hors bande dans l'analyse TR 101 290 (SEG.DISC.01, SEG.CONT.01) :
//! deux TS courts mis bout à bout, compteurs de continuité et PCR qui ne suivent pas à la
//! jonction. Sans déclaration, la jonction est un vrai défaut (1.4, 2.3b) ; déclarée
//! (`AnalysisOptions::discontinuities`, le même `Arc` que l'index), rien n'y est levé, pendant
//! l'indexation comme à la réanalyse.

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation)]

use std::sync::Arc;
use std::time::Duration;

use ma_core::{Discontinuities, Family, Pcr};
use ma_io::ReadAt;
use ma_io::testing::MemSource;
use ma_store::{MessageFilter, PageFrom, RunKind, Store, StoreOptions, StoredMessage, Workspace};
use ma_tr101290::{AnalysisOptions, Launch, TrConfig, TransportAnalysis};
use ma_ts::testutil::{AfSpec, packet, pat, pmt, psi_packets};
use ma_ts::{IndexOptions, PacketFormat, TsIndex, spawn_index_observed};

/// Borne des attentes de fin (jamais atteinte sur une machine saine).
const IDLE: Duration = Duration::from_secs(120);
const PMT_PID: u16 = 0x1000;
const VIDEO: u16 = 0x100;
const CC_ERROR: &str = "tr-cc-error";
const PCR_REPETITION: &str = "tr-pcr-repetition";
const PCR_DISCONTINUITY: &str = "tr-pcr-discontinuity";

/// TS de `n` paquets de 0x100 (un PCR par paquet, 10 ms d'écart, à partir de `pcr0`), PAT et
/// PMT tous les 20 paquets ; tous les compteurs partent de `cc0`.
fn ts(cc0: u8, pcr0: u64, n: u64) -> Vec<u8> {
    let mut packets: Vec<[u8; 188]> = Vec::new();
    let (mut cc_psi, mut cc_v) = (cc0, cc0);
    for i in 0..n {
        if i % 20 == 0 {
            packets.extend(psi_packets(0, &pat(1, 0, &[(1, PMT_PID)]), cc_psi));
            packets.extend(psi_packets(
                PMT_PID,
                &pmt(1, 0, VIDEO, &[], &[(0x02, VIDEO, &[])]),
                cc_psi,
            ));
            cc_psi = cc_psi.wrapping_add(1) & 0x0F;
        }
        let af = AfSpec {
            discontinuity: false,
            random_access: false,
            pcr: Some(Pcr {
                base: pcr0 + i * 900,
                ext: 0,
            }),
        };
        packets.push(packet(VIDEO, false, cc_v, Some(af), &[0x55; 100]));
        cc_v = cc_v.wrapping_add(1) & 0x0F;
    }
    packets.iter().flatten().copied().collect()
}

/// Deux TS de 2 s : le 2e avec des compteurs qui ne suivent pas et un PCR 100 s plus loin.
/// Rend le flux et l'offset de la jonction.
fn joined() -> (Vec<u8>, u64) {
    let a = ts(0, 90_000, 200);
    let cut = a.len() as u64;
    (
        [a, ts(3, 90_000 + 200 * 900 + 9_000_000, 200)].concat(),
        cut,
    )
}

/// Messages TR 101 290 de l'analyse courante.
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

/// Indexation de `data` avec l'analyse TR 101 290 greffée ; `at` : discontinuités déclarées.
fn analyse(data: Vec<u8>, at: &[u64]) -> (Arc<TransportAnalysis>, Arc<Store>) {
    let disc = Discontinuities::new(at.to_vec());
    let store = Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap();
    let src: Arc<dyn ReadAt> = Arc::new(MemSource::new(data));
    let len = src.len();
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
    ta.attach(index, src);
    handle.join().unwrap();
    assert!(ta.wait_idle(IDLE), "analyse non terminée");
    (ta, store)
}

/// Occurrences `id` d'offset dans `[from, to)`.
fn at(msgs: &[StoredMessage], id: &str, from: u64, to: u64) -> usize {
    msgs.iter()
        .filter(|m| m.id == id && m.offset.is_some_and(|o| o >= from && o < to))
        .count()
}

#[ma_trace::covers("SEG.CONT.01")]
#[test]
fn undeclared_join_reports_cc_errors() {
    let (data, cut) = joined();
    let (_ta, store) = analyse(data, &[]);
    let msgs = tr_messages(&store);
    // Compteurs de la PAT, de la PMT et de 0x100 : 1.4 au paquet de jonction et juste après.
    assert!(at(&msgs, CC_ERROR, cut, cut + 1) == 1, "{msgs:?}");
    assert_eq!(at(&msgs, CC_ERROR, cut, cut + 3 * 188), 3, "{msgs:?}");
    // Saut de PCR (2.3b) au 1er PCR du 2e TS.
    assert_eq!(
        at(&msgs, PCR_DISCONTINUITY, cut, cut + 3 * 188),
        1,
        "{msgs:?}"
    );
    // Rien ailleurs : le défaut est celui de la jonction.
    assert_eq!(at(&msgs, CC_ERROR, 0, u64::MAX), 3, "{msgs:?}");
}

#[ma_trace::covers("SEG.DISC.01", "SEG.CONT.01")]
#[test]
fn declared_join_no_cc_no_pcr_errors() {
    let (data, cut) = joined();
    let (ta, store) = analyse(data, &[cut]);
    let check = |msgs: &[StoredMessage]| {
        for id in [CC_ERROR, PCR_REPETITION, PCR_DISCONTINUITY] {
            assert_eq!(at(msgs, id, 0, u64::MAX), 0, "{id} : {msgs:?}");
        }
    };
    check(&tr_messages(&store));
    // Réanalyse : même lecture de la liste partagée.
    ta.analyze(&[RunKind::Tr], TrConfig::default()).unwrap();
    assert!(ta.wait_idle(IDLE), "réanalyse non terminée");
    check(&tr_messages(&store));
}
