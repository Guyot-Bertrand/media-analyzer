//! Limites reconstituées (`AnalysisOptions::soft_boundaries`, HLS.RECON.06) : un défaut de
//! continuité levé au 1er paquet **de chaque PID** après une limite qui touche un segment
//! reconstitué (1er PCR du PID de PCR pour 2.3) passe d'erreur à avertissement et porte
//! `reconstructed = "true"`. Plus loin sur le même PID, le même défaut reste une erreur. Une
//! limite reconstituée n'ouvre ni époque ni rien d'autre : seule la gravité change.

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation)]

use std::sync::Arc;
use std::time::Duration;

use ma_core::{Family, Indicator, IndicatorState, Param, Pcr, Severity};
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
const AUDIO: u16 = 0x101;
const CC_ERROR: &str = "tr-cc-error";
const PCR_DISCONTINUITY: &str = "tr-pcr-discontinuity";

fn pcr(base: u64) -> AfSpec {
    AfSpec {
        discontinuity: false,
        random_access: false,
        pcr: Some(Pcr { base, ext: 0 }),
    }
}

/// TS de `n` créneaux : vidéo (un PCR par paquet, 10 ms d'écart) et audio à chaque créneau,
/// PAT et PMT tous les 20. L'audio se tait pendant les 40 créneaux qui suivent `cut`, puis
/// reprend avec un saut de compteur (+5) ; un 2e saut (+3) à `cut + 100`. Rend le flux, l'offset
/// du créneau `cut` (la limite) et ceux des deux reprises sautées.
fn ts_with_audio_gap(n: u64, cut: u64) -> (Vec<u8>, u64, u64, u64) {
    let mut packets: Vec<[u8; 188]> = Vec::new();
    let (mut cc_psi, mut cc_v, mut cc_a) = (0u8, 0u8, 0u8);
    let (mut b, mut first_jump, mut second_jump) = (0, 0, 0);
    for i in 0..n {
        if i == cut {
            b = packets.len() as u64 * 188;
        }
        if i % 20 == 0 {
            packets.extend(psi_packets(0, &pat(1, 0, &[(1, PMT_PID)]), cc_psi));
            packets.extend(psi_packets(
                PMT_PID,
                &pmt(1, 0, VIDEO, &[], &[(0x02, VIDEO, &[]), (0x04, AUDIO, &[])]),
                cc_psi,
            ));
            cc_psi = cc_psi.wrapping_add(1) & 0x0F;
        }
        packets.push(packet(
            VIDEO,
            false,
            cc_v,
            Some(pcr(90_000 + i * 900)),
            &[0x55; 100],
        ));
        cc_v = cc_v.wrapping_add(1) & 0x0F;
        if (cut..cut + 40).contains(&i) {
            continue;
        }
        if i == cut + 40 {
            cc_a = cc_a.wrapping_add(5) & 0x0F;
            first_jump = packets.len() as u64 * 188;
        }
        if i == cut + 100 {
            cc_a = cc_a.wrapping_add(3) & 0x0F;
            second_jump = packets.len() as u64 * 188;
        }
        packets.push(packet(AUDIO, false, cc_a, None, &[0x66; 184]));
        cc_a = cc_a.wrapping_add(1) & 0x0F;
    }
    (
        packets.iter().flatten().copied().collect(),
        b,
        first_jump,
        second_jump,
    )
}

/// Deux TS de 2 s, vidéo seule : le 2e avec des compteurs qui ne suivent pas et un PCR 100 s
/// plus loin. Rend le flux et l'offset de la jonction.
fn joined() -> (Vec<u8>, u64) {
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
            packets.push(packet(
                VIDEO,
                false,
                cc_v,
                Some(pcr(pcr0 + i * 900)),
                &[0x55; 100],
            ));
            cc_v = cc_v.wrapping_add(1) & 0x0F;
        }
        packets.iter().flatten().copied().collect()
    }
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

/// Indexation de `data` avec l'analyse TR 101 290 greffée ; `soft` : limites reconstituées
/// (index et analyse).
fn analyse(data: Vec<u8>, soft: &[u64]) -> (Arc<TransportAnalysis>, Arc<Store>, Arc<TsIndex>) {
    let src: Arc<dyn ReadAt> = Arc::new(MemSource::new(data));
    let soft: Arc<[u64]> = Arc::from(soft);
    let store = Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap();
    let len = src.len();
    let (ta, observers) = TransportAnalysis::prepare(
        Arc::clone(&store),
        PacketFormat::Ts188,
        0,
        len,
        AnalysisOptions {
            tr: Launch::WithIndex,
            bitrate: Launch::OnDemand,
            soft_boundaries: Arc::clone(&soft),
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
            soft_boundaries: soft,
            ..IndexOptions::default()
        },
        Box::new(store.message_sink()),
        observers,
    );
    ta.attach(Arc::clone(&index), src);
    handle.join().unwrap();
    assert!(ta.wait_idle(IDLE), "analyse non terminée");
    (ta, store, index)
}

/// État de 1.4 sur `pid` dans l'analyse courante.
fn cc_state(ta: &TransportAnalysis, pid: u16) -> IndicatorState {
    ta.states()
        .unwrap()
        .into_iter()
        .find(|r| r.indicator == Indicator::Continuity && r.pid == Some(pid))
        .map(|r| r.state)
        .unwrap()
}

fn reconstructed(m: &StoredMessage) -> bool {
    m.params
        .iter()
        .any(|(k, v)| k == "reconstructed" && *v == Param::Text("true".into()))
}

/// Occurrences `id` à l'offset `at`.
fn at<'a>(msgs: &'a [StoredMessage], id: &str, at: u64) -> Vec<&'a StoredMessage> {
    msgs.iter()
        .filter(|m| m.id == id && m.offset == Some(at))
        .collect()
}

#[ma_trace::covers("HLS.RECON.06")]
#[test]
fn soft_boundary_downgrades_first_packet_of_each_pid() {
    let (data, b, first, second) = ts_with_audio_gap(400, 150);
    let check = |msgs: &[StoredMessage]| {
        // Reprise de l'audio, 40 créneaux après la limite : 1er paquet du PID après elle.
        let m = at(msgs, CC_ERROR, first);
        assert_eq!(m.len(), 1, "{msgs:?}");
        assert_eq!(m[0].pid, Some(AUDIO));
        assert_eq!(m[0].severity, Severity::Warning, "{:?}", m[0]);
        assert!(reconstructed(m[0]), "{:?}", m[0]);
        // Plus loin sur le même PID : une erreur, sans marque.
        let m = at(msgs, CC_ERROR, second);
        assert_eq!(m.len(), 1, "{msgs:?}");
        assert_eq!(m[0].severity, Severity::Error, "{:?}", m[0]);
        assert!(!reconstructed(m[0]), "{:?}", m[0]);
        // Rien d'autre de levé : la limite elle-même n'est pas un défaut.
        assert_eq!(
            msgs.iter().filter(|m| m.id == CC_ERROR).count(),
            2,
            "{msgs:?}"
        );
    };
    let (ta, store, index) = analyse(data, &[b]);
    check(&tr_messages(&store));
    // Un défaut franc sur le PID en plus du défaut rétrogradé : 1.4 reste en erreur.
    assert_eq!(cc_state(&ta, AUDIO), IndicatorState::Error);
    // La limite reconstituée n'ouvre aucune époque.
    assert_eq!(index.epochs(1).len(), 1, "{:?}", index.epochs(1));
    // Réanalyse : mêmes limites.
    ta.analyze(&[RunKind::Tr], TrConfig::default()).unwrap();
    assert!(ta.wait_idle(IDLE), "réanalyse non terminée");
    check(&tr_messages(&store));
}

#[ma_trace::covers("HLS.RECON.06")]
#[test]
fn soft_boundary_marks_cc_and_pcr_defects_at_the_join() {
    let (data, cut) = joined();
    // Sans limite reconstituée : erreurs de continuité, PCR sans marque (décision 8).
    let (plain_ta, plain, _) = analyse(data.clone(), &[]);
    assert_eq!(cc_state(&plain_ta, VIDEO), IndicatorState::Error);
    let msgs = tr_messages(&plain);
    let cc: Vec<_> = msgs.iter().filter(|m| m.id == CC_ERROR).collect();
    assert_eq!(cc.len(), 3, "{msgs:?}");
    assert!(
        cc.iter()
            .all(|m| m.severity == Severity::Error && !reconstructed(m))
    );
    // Limite reconstituée à la jonction : les 3 PID (PAT, PMT, vidéo) rétrogradés et marqués,
    // le saut de PCR marqué.
    let (soft_ta, soft, index) = analyse(data, &[cut]);
    // L'indicateur 1.4 suit la rétrogradation : ses seuls défauts sont à la limite.
    for pid in [0, PMT_PID, VIDEO] {
        assert_eq!(cc_state(&soft_ta, pid), IndicatorState::Warning, "{pid:#x}");
    }
    let msgs = tr_messages(&soft);
    let cc: Vec<_> = msgs.iter().filter(|m| m.id == CC_ERROR).collect();
    assert_eq!(cc.len(), 3, "{msgs:?}");
    assert!(
        cc.iter()
            .all(|m| m.severity == Severity::Warning && reconstructed(m)),
        "{cc:?}"
    );
    let pcr: Vec<_> = msgs.iter().filter(|m| m.id == PCR_DISCONTINUITY).collect();
    assert_eq!(pcr.len(), 1, "{msgs:?}");
    assert!(reconstructed(pcr[0]), "{:?}", pcr[0]);
    assert_eq!(pcr[0].severity, Severity::Warning);
    // Les époques suivent la rupture réelle du PCR (saut de plus d'1 s), pas la limite.
    assert_eq!(index.epochs(1).len(), 2, "{:?}", index.epochs(1));
}

/// 1er paquet de la vidéo après la limite sans charge utile (champ d'adaptation seul, PCR) : son
/// compteur n'est pas contrôlé, le saut se voit au paquet suivant, qui porte la marque.
#[ma_trace::covers("HLS.RECON.06")]
#[test]
fn soft_boundary_mark_waits_for_a_payload_packet() {
    let (data, cut) = joined();
    // Paquet AF seul (longueur 183), même PID, PCR et compteur que le 1er de la vidéo après la
    // limite, inséré devant lui.
    let video = (cut as usize..data.len())
        .step_by(188)
        .find(|&i| u16::from_be_bytes([data[i + 1] & 0x1F, data[i + 2]]) == VIDEO)
        .unwrap();
    let mut only = data[video..video + 188].to_vec();
    only[3] = 0x20 | (only[3] & 0x0F);
    let af = usize::from(only[4]);
    only[4] = 183;
    only[5 + af..].fill(0xFF);
    let data = [&data[..video], &only, &data[video..]].concat();
    let (ta, store, _) = analyse(data, &[cut]);
    let msgs = tr_messages(&store);
    let cc = at(&msgs, CC_ERROR, video as u64 + 188);
    assert_eq!(cc.len(), 1, "{msgs:?}");
    assert_eq!(cc[0].severity, Severity::Warning, "{:?}", cc[0]);
    assert!(reconstructed(cc[0]), "{:?}", cc[0]);
    assert_eq!(cc_state(&ta, VIDEO), IndicatorState::Warning);
}
