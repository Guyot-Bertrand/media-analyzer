//! Événements du scanner (créneaux à synchro fausse, adaptation invalide, resynchronisation)
//! et horloge d'arrivée sur des octets quelconques : les créneaux sont numérotés sans trou, une
//! reprise porte le numéro du créneau suivant, les offsets ne reculent jamais.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ma_core::VecSink;
use ma_io::testing::MemSource;
use ma_ts::{
    ArrivalClock, PacketFormat, PacketScanner, ScanEvent, detect_format, parse_packet_unsynced,
};

fuzz_target!(|data: &[u8]| {
    let (format, start) = detect_format(data).unwrap_or((PacketFormat::Ts188, 0));
    let src = MemSource::new(data.to_vec());
    let mut sink = VecSink::default();
    let mut scanner = PacketScanner::new(&src, format, start as u64, None);
    let mut clock = ArrivalClock::new();
    let mut next_index = 0u64;
    let mut last_offset: Option<u64> = None;
    loop {
        // Source en mémoire : toute erreur (`ts-scanner-inconsistent`) est un défaut.
        let ev = match scanner.next_event(&mut sink) {
            Ok(Some(ev)) => ev,
            Ok(None) => break,
            Err(e) => panic!("erreur du scanner : {e:?}"),
        };
        let (offset, index, slot) = match ev {
            ScanEvent::Packet(p) => {
                if let Some(af) = p.packet.adaptation
                    && let Some(pcr) = af.pcr
                {
                    clock.see(p.packet.header.pid, p.offset, pcr, af.discontinuity);
                }
                (p.offset, p.index, true)
            }
            ScanEvent::BadSync { offset, index, raw } => {
                let _ = parse_packet_unsynced(raw);
                (offset, index, true)
            }
            ScanEvent::BadAdaptation { offset, index, .. } => (offset, index, true),
            ScanEvent::Resync {
                lost,
                resumed,
                index,
            } => {
                assert!(resumed > lost);
                (lost, index, false)
            }
        };
        assert_eq!(index, next_index);
        if slot {
            next_index += 1;
        }
        if let Some(l) = last_offset {
            assert!(if slot { offset > l } else { offset >= l });
        }
        last_offset = Some(offset);
        let _ = clock.arrival(offset);
        if sink.messages.len() > 1024 {
            sink.messages.clear();
        }
    }
    let _ = clock.reference_time();
});
