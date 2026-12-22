//! TS à débit variable (M8a, Tâche 9 ; RPT.ARRIVAL.02) : `bars_vbr`, la mire de M7 multiplexée
//! sans `-muxrate`. L'image I sans perte pèse environ 75 fois une P (297 paquets entre les PCR
//! 422 et 719, à 40 ms l'un de l'autre), plus de 2 s de flux au débit médian : l'arrivée
//! extrapolée ne doit pas en faire un retard de PAT (1.3), de PMT (1.5) ni de PTS (2.5). Le flux
//! reste conforme en temps des PCR, sauf une 2.3a vraie (PCR 3 et 301 à 80 ms) ; un flux à débit
//! variable avance moins que prévu sans rupture de PCR : une seule époque.

use std::sync::Arc;
use std::time::Duration;

use ma_core::{Discontinuities, Family, Pcr};
use ma_io::ReadAt;
use ma_io::testing::MemSource;
use ma_store::{MessageFilter, PageFrom, Store, StoreOptions, StoredMessage, Workspace};
use ma_testkit::corpus_file;
use ma_tr101290::{AnalysisOptions, Launch, TransportAnalysis};
use ma_ts::{ArrivalClock, IndexOptions, PacketFormat, TsIndex, spawn_index_observed};

/// Borne des attentes de fin (jamais atteinte sur une machine saine).
const IDLE: Duration = Duration::from_secs(120);
/// Programme de la mire (`FFmpeg` : programme 1).
const PROGRAM: u16 = 1;
/// PID vidéo de la mire, porteur du PCR.
const VIDEO: u16 = 0x100;

/// PCR de `VIDEO` dans `data` : (offset du paquet, PCR).
fn pcrs(data: &[u8]) -> Vec<(u64, Pcr)> {
    let mut out = Vec::new();
    for (k, p) in data.as_chunks::<188>().0.iter().enumerate() {
        let pid = (u16::from(p[1] & 0x1F) << 8) | u16::from(p[2]);
        if pid == VIDEO && p[3] & 0x20 != 0 && p[4] >= 7 && p[5] & 0x10 != 0 {
            let b = &p[6..12];
            let base = (u64::from(b[0]) << 25)
                | (u64::from(b[1]) << 17)
                | (u64::from(b[2]) << 9)
                | (u64::from(b[3]) << 1)
                | (u64::from(b[4]) >> 7);
            let ext = (u16::from(b[4] & 1) << 8) | u16::from(b[5]);
            out.push(((k * 188) as u64, Pcr { base, ext }));
        }
    }
    out
}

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

/// Garde contre un test vide : `bars_vbr` est bien à débit variable au-delà de l'ancienne
/// hypothèse de l'horloge (sa plus grosse rafale entre deux PCR à 100 ms au plus dépasse 1 s au
/// débit médian des intervalles) ; et le délai reste borné : sans PCR après le dernier, l'arrivée
/// avance de nouveau après 3 fois cette rafale d'octets (environ 7,2 s au débit médian).
#[test]
fn bars_vbr_is_vbr_and_lost_pcr_delay_is_bounded() {
    let data = std::fs::read(corpus_file("bars_vbr")).unwrap();
    let pcrs = pcrs(&data);
    // Intervalles valides (0 < ΔPCR ≤ 100 ms) : (octets, ticks).
    let mut iv: Vec<(u64, u64)> = pcrs
        .windows(2)
        .map(|w| (w[1].0 - w[0].0, w[1].1.ticks() - w[0].1.ticks()))
        .filter(|&(_, t)| t > 0 && t <= 2_700_000)
        .collect();
    let burst = iv.iter().map(|i| i.0).max().unwrap();
    iv.sort_by_key(|&(b, t)| u128::from(b) * 1_000_000_000 / u128::from(t));
    let (mb, mt) = iv[(iv.len() - 1) / 2];
    // Plus de 1 s au débit médian (octets × ticks médians > 27 MHz × octets médians).
    assert!(
        u128::from(burst) * u128::from(mt) > 27_000_000 * u128::from(mb),
        "rafale {burst} octets, médiane {mb} octets en {mt} ticks : pas VBR"
    );
    // Délai borné après le dernier PCR.
    let mut clock = ArrivalClock::new();
    for &(o, pcr) in &pcrs {
        clock.see(VIDEO, o, pcr, false);
    }
    let (o, _) = *pcrs.last().unwrap();
    let cap = clock.arrival(o).unwrap() + 100 * 27_000;
    let resumed = (o..o + 1_000_000)
        .step_by(188)
        .find(|&q| clock.arrival(q).unwrap() > cap + 1)
        .expect("arrivée figée")
        - o;
    assert!(
        resumed.abs_diff(3 * burst) <= 188,
        "reprise après {resumed} octets, rafale {burst}"
    );
    let bps = clock.median_rate_bps().unwrap();
    // Entre 6 et 8,5 s au débit médian (en ms, sans flottant).
    let ms = resumed * 8 * 1_000 / bps;
    assert!((6_000..8_500).contains(&ms), "{ms} ms à {bps} b/s");
}

#[test]
fn bars_vbr_single_epoch() {
    let (index, _msgs) = analyse();
    let epochs = index.epochs(PROGRAM);
    assert_eq!(epochs.len(), 1, "{epochs:?}");
}
