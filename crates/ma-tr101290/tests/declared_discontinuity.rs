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
use ma_io::testing::MemSource;
use ma_io::{IoError, Locality, NetErrorKind, ReadAt, Source, SourceImpl};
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
/// 2.4 et 2.5.
const PCR_ACCURACY: &str = "tr-pcr-accuracy";
const PTS_ABSENT: &str = "tr-pts-absent";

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
    analyse_source(
        Arc::new(MemSource::new(data)),
        Discontinuities::new(at.to_vec()),
    )
}

/// Indexation de `src` avec l'analyse TR 101 290 greffée, discontinuités de `disc`.
fn analyse_source(
    src: Arc<dyn ReadAt>,
    disc: Arc<Discontinuities>,
) -> (Arc<TransportAnalysis>, Arc<Store>) {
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
        // Ni 2.4 ni 2.5 aux paquets de la jonction.
        for id in [PCR_ACCURACY, PTS_ABSENT] {
            assert_eq!(at(msgs, id, cut, cut + 3 * 188), 0, "{id} : {msgs:?}");
        }
    };
    check(&tr_messages(&store));
    // Réanalyse : même lecture de la liste partagée.
    ta.analyze(&[RunKind::Tr], TrConfig::default()).unwrap();
    assert!(ta.wait_idle(IDLE), "réanalyse non terminée");
    check(&tr_messages(&store));
}

/// Source HTTP de test : la plage `lost` est un segment perdu (toute lecture qui l'atteint
/// échoue) ; la reprise rend sa fin et la déclare dans la liste partagée.
#[derive(Debug)]
struct Lossy {
    inner: MemSource,
    lost: std::ops::Range<u64>,
    disc: Arc<Discontinuities>,
}

impl ReadAt for Lossy {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let end = offset + buf.len() as u64;
        if offset < self.lost.end && end > self.lost.start {
            return Err(IoError::Net {
                kind: NetErrorKind::Status(404),
                url: "http://127.0.0.1/s1.ts".into(),
            });
        }
        self.inner.read_at(offset, buf)
    }
}

impl SourceImpl for Lossy {
    fn check_unchanged(&self) -> Result<(), IoError> {
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Remote
    }

    fn resume_after(&self, failed_offset: u64) -> Option<u64> {
        (failed_offset < self.lost.end).then(|| {
            self.disc.push(self.lost.clone());
            self.lost.end
        })
    }

    fn failed_segment_start(&self, offset: u64) -> Option<u64> {
        (offset < self.lost.end).then_some(self.lost.start)
    }
}

/// Segment perdu entre les deux TS : l'indexation et la réanalyse le sautent par
/// `resume_after`, qui déclare la jonction ; ni 1.4 ni 2.3 n'y sont levés, ni 2.4 ni 2.5 de plus
/// que sur la jonction sans perte déclarée.
#[ma_trace::covers("SEG.MISSING.01", "SEG.CONT.01")]
#[test]
fn lost_segment_resumes_without_tr_errors() {
    let (data, cut) = joined();
    let (_ta, plain) = analyse(data.clone(), &[cut]);
    let lost = cut..cut + 50 * 188;
    let lossy = [
        &data[..cut as usize],
        &vec![0u8; 50 * 188],
        &data[cut as usize..],
    ]
    .concat();
    let disc = Discontinuities::empty();
    let src: Arc<dyn ReadAt> = Arc::new(Source::Http(Arc::new(Lossy {
        inner: MemSource::new(lossy),
        lost: lost.clone(),
        disc: Arc::clone(&disc),
    })));
    let (ta, store) = analyse_source(src, Arc::clone(&disc));
    assert_eq!(disc.to_vec(), vec![lost.end]);
    let reference = tr_messages(&plain);
    let check = |msgs: &[StoredMessage]| {
        for id in [CC_ERROR, PCR_REPETITION, PCR_DISCONTINUITY] {
            assert_eq!(at(msgs, id, 0, u64::MAX), 0, "{id} : {msgs:?}");
        }
        // Mêmes occurrences (2.4, 2.5 et tous les autres indicateurs) que sur la jonction sans
        // perte : le segment perdu n'en ajoute aucune (pas de 1.3 ni de 2.3a sur ses octets).
        let ids = |m: &[StoredMessage]| {
            let mut v: Vec<String> = m.iter().map(|m| m.id.clone()).collect();
            v.sort();
            v
        };
        assert_eq!(ids(msgs), ids(&reference), "{msgs:?}");
        for id in [PCR_ACCURACY, PTS_ABSENT] {
            assert_eq!(
                at(msgs, id, 0, u64::MAX),
                at(&reference, id, 0, u64::MAX),
                "{id} : {msgs:?}"
            );
        }
        // Des contrôles ont bien eu lieu des deux côtés du segment perdu.
        assert!(at(msgs, PCR_ACCURACY, lost.end, u64::MAX) > 0, "{msgs:?}");
    };
    check(&tr_messages(&store));
    // Réanalyse : même lecteur (crochets de reprise transmis), même résultat.
    ta.analyze(&[RunKind::Tr], TrConfig::default()).unwrap();
    assert!(ta.wait_idle(IDLE), "réanalyse non terminée");
    assert_eq!(disc.to_vec(), vec![lost.end]);
    check(&tr_messages(&store));
}

/// Deux clips à une seule PAT et une seule PMT chacun, toutes au compteur 0 : les tables du 2e
/// (autre PID de PMT, autre PID vidéo) sont lues, pas prises pour des doublons ; aucune PMT ni
/// aucun PID du 1er clip n'est attendu ensuite.
#[ma_trace::covers("SEG.DISC.01")]
#[test]
fn tables_after_a_declared_join_are_never_duplicates() {
    let clip = |pmt_pid: u16, video: u16, pcr0: u64| -> Vec<u8> {
        let mut packets = vec![psi_packets(0, &pat(1, 0, &[(1, pmt_pid)]), 0)[0]];
        let section = pmt(1, 0, video, &[], &[(0x02, video, &[])]);
        packets.extend(psi_packets(pmt_pid, &section, 0));
        for i in 0..45u64 {
            let af = AfSpec {
                discontinuity: false,
                random_access: false,
                pcr: Some(Pcr {
                    base: pcr0 + i * 900,
                    ext: 0,
                }),
            };
            packets.push(packet(video, false, i as u8 & 0x0F, Some(af), &[0x55; 100]));
        }
        packets.concat()
    };
    let a = clip(PMT_PID, VIDEO, 90_000);
    let cut = a.len() as u64;
    let data = [a, clip(PMT_PID + 1, VIDEO + 1, 9_000_000)].concat();
    let (_ta, store) = analyse(data, &[cut]);
    let msgs = tr_messages(&store);
    // La nouvelle carte des programmes est celle du 2e clip : son PID vidéo y est déclaré.
    let undeclared: Vec<_> = msgs
        .iter()
        .filter(|m| m.offset.is_some_and(|o| o >= cut))
        .map(|m| (&m.id, m.pid))
        .collect();
    assert!(undeclared.is_empty(), "{undeclared:?}");
}
