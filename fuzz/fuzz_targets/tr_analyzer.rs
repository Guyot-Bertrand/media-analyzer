//! Analyseur TR 101 290 et compteur de débits sur des octets quelconques : scanner
//! (`next_event`), horloge d'arrivée de la passe, `TrAnalyzer` (tous les indicateurs actifs,
//! réglages de la norme) et `BitrateMeter`, relevés comme le fait l'observateur ; aucune panique.
//!
//! Deux modes, choisis par le premier octet :
//! - octets bruts (TS, TTS, 204/208 octets, ou rien de reconnaissable) ;
//! - `0xA5` : multiplex synthétique piloté par les octets suivants (PAT et PMT valides, puis des
//!   paquets de PCR, de PES à PTS, de tables et de bourrage aux valeurs choisies par le fuzzer :
//!   sauts, reculs, discontinuités, compteurs faux, PCR aux bornes du bouclage). Ce mode atteint
//!   les contrôles de PCR (2.3a, 2.3b, 2.4, droite de la minute) et de PTS, que des octets bruts
//!   n'atteignent presque jamais.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ma_core::{Pcr, VecSink};
use ma_io::testing::MemSource;
use ma_tr101290::{BitrateMeter, TrAnalyzer, TrConfig, TrOutput};
use ma_ts::testutil::{AfSpec, packet, pat, pes_bytes_with_id, pmt, psi_packets};
use ma_ts::{ArrivalClock, PacketFormat, PacketScanner, ScanEvent, detect_format};

/// Marque du mode synthétique.
const SYNTH: u8 = 0xA5;
/// Paquets synthétiques au plus (borne le coût d'une exécution).
const MAX_PACKETS: usize = 3_000;
/// PCR sur 42 bits (base de 33 bits × 300).
const PCR_WRAP: u64 = (1 << 33) * 300;
/// Relevé des lots tous les `BATCH` événements (comme `publish`).
const BATCH: usize = 256;

/// Multiplex synthétique : PAT et PMT (programme 1 : vidéo 0x100 porteuse du PCR, audio 0x101 ;
/// programme 2 : audio 0x201 porteur du PCR), puis un paquet (ou une rafale de bourrage) par
/// enregistrement de 8 octets.
fn synth(data: &[u8]) -> Vec<u8> {
    let pat_s = pat(1, 0, &[(1, 0x1000), (2, 0x1001)]);
    let pmt1 = pmt(
        1,
        0,
        0x100,
        &[],
        &[(0x1B, 0x100, &[][..]), (0x03, 0x101, &[][..])],
    );
    let pmt2 = pmt(2, 0, 0x201, &[], &[(0x03, 0x201, &[][..])]);
    let mut out: Vec<[u8; 188]> = Vec::new();
    let mut cc = [0u8; 8];
    let tables = |out: &mut Vec<[u8; 188]>, cc: &mut [u8; 8]| {
        for (k, (pid, s)) in [(0u16, &pat_s), (0x1000, &pmt1), (0x1001, &pmt2)]
            .into_iter()
            .enumerate()
        {
            out.extend(psi_packets(pid, s, cc[k]));
            cc[k] = (cc[k] + 1) & 0x0F;
        }
    };
    tables(&mut out, &mut cc);
    let mut pcr = [0u64; 2];
    let mut pts = 0u64;
    for r in data.chunks_exact(8) {
        if out.len() >= MAX_PACKETS {
            break;
        }
        let v = u64::from_le_bytes(r.try_into().unwrap_or([0; 8]));
        let flags = r[0];
        match flags & 0x07 {
            // PCR sur 0x100 ou 0x201 : pas signé de 32 bits, ou valeur absolue sur 42 bits.
            0..=2 => {
                let k = usize::from(flags >> 3 & 1);
                let pid = [0x100, 0x201][k];
                let step = i64::from((v >> 16) as i32);
                pcr[k] = if flags & 0x10 != 0 {
                    (v >> 16) % PCR_WRAP
                } else {
                    (pcr[k] as i64)
                        .wrapping_add(step)
                        .rem_euclid(PCR_WRAP as i64) as u64
                };
                let af = AfSpec {
                    discontinuity: flags & 0x20 != 0,
                    random_access: false,
                    pcr: Some(Pcr {
                        base: pcr[k] / 300,
                        ext: (pcr[k] % 300) as u16,
                    }),
                };
                // Compteur faux sur demande (bit 6), charge utile ou champ d'adaptation seul.
                let c = &mut cc[3 + k];
                if flags & 0x40 == 0 {
                    *c = (*c + 1) & 0x0F;
                }
                out.push(packet(pid, false, *c, Some(af), &[0x11; 40]));
            }
            // Début de PES audio à PTS (0x101 ou 0x201), éventuellement embrouillé.
            3 => {
                let pid = if flags & 0x08 != 0 { 0x201 } else { 0x101 };
                pts = if flags & 0x10 != 0 {
                    (v >> 16) & ((1 << 33) - 1)
                } else {
                    pts.wrapping_add(u64::from((v >> 16) as u16)) & ((1 << 33) - 1)
                };
                let pes = pes_bytes_with_id(0xC0, Some(pts), None, &[0x55; 64], 0);
                let c = &mut cc[5 + usize::from(flags >> 3 & 1)];
                *c = (*c + 1) & 0x0F;
                let mut p = packet(pid, true, *c, None, &pes);
                if flags & 0x20 != 0 {
                    p[3] |= 0x80;
                }
                out.push(p);
            }
            // Tables répétées.
            4 => tables(&mut out, &mut cc),
            // Bourrage : 1 à 64 paquets nuls.
            5 => {
                let n = 1 + usize::from(r[1] & 0x3F);
                out.extend(std::iter::repeat_n(packet(0x1FFF, false, 0, None, &[]), n));
            }
            // Paquet quelconque : en-tête choisi par le fuzzer (TEI, PID, embrouillage…).
            _ => {
                let mut p = packet(0x100, false, 0, None, &[0x22; 184]);
                p[1..4].copy_from_slice(&r[1..4]);
                out.push(p);
            }
        }
    }
    out.truncate(MAX_PACKETS);
    out.into_iter().flatten().collect()
}

fuzz_target!(|data: &[u8]| {
    let bytes = match data.split_first() {
        Some((&SYNTH, rest)) => synth(rest),
        _ => data.to_vec(),
    };
    let (format, start) = detect_format(&bytes).unwrap_or((PacketFormat::Ts188, 0));
    let src = MemSource::new(bytes);
    let mut sink = VecSink::default();
    let mut scanner = PacketScanner::new(&src, format, start as u64, None);
    let mut clock = ArrivalClock::new();
    let mut analyzer = TrAnalyzer::new(TrConfig::default(), format);
    let mut meter = BitrateMeter::new(format);
    let mut out: Vec<TrOutput> = Vec::new();
    let mut last_arrival = None;
    let mut events = 0usize;
    loop {
        // Source en mémoire : toute erreur (`ts-scanner-inconsistent`) est un défaut.
        let ev = match scanner.next_event(&mut sink) {
            Ok(Some(ev)) => ev,
            Ok(None) => break,
            Err(e) => panic!("erreur du scanner : {e:?}"),
        };
        // Comme la passe : l'horloge prend le PCR du paquet, puis chaque observateur reçoit
        // l'événement et son arrivée.
        let offset = match &ev {
            ScanEvent::Packet(p) => {
                if let Some(af) = p.packet.adaptation
                    && let Some(pcr) = af.pcr
                {
                    clock.see(p.packet.header.pid, p.offset, pcr, af.discontinuity);
                }
                p.offset
            }
            ScanEvent::BadSync { offset, .. } | ScanEvent::BadAdaptation { offset, .. } => *offset,
            ScanEvent::Resync { lost, .. } => *lost,
        };
        let arrival = clock.arrival(offset);
        analyzer.reference_time(clock.reference_time());
        analyzer.event(&ev, arrival, &mut out);
        meter.event(&ev, arrival);
        last_arrival = arrival.or(last_arrival);
        events += 1;
        if events % BATCH == 0 {
            // Relevés de l'observateur à chaque lot.
            out.clear();
            let _ = analyzer.take_pcr_info();
            let _ = meter.take_batch(last_arrival);
            let _ = analyzer.states();
        }
        if sink.messages.len() > 1024 {
            sink.messages.clear();
        }
    }
    analyzer.finish(&mut out);
    let _ = analyzer.take_pcr_info();
    let _ = meter.take_batch(None);
    let states = analyzer.states();
    assert!(!states.is_empty(), "aucun état d'indicateur");
});
