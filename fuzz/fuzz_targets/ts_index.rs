//! Indexation complète (AU, PCR, structure, événements) d'une source en mémoire, sur une base de travail
//! neuve par entrée (un espace de travail temporaire partagé par les entrées).
#![no_main]

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use libfuzzer_sys::fuzz_target;
use ma_core::{DependsOn, Integrity, LostWhy, VecSink};
use ma_io::testing::MemSource;
use ma_store::{MAX_EVENT_PAYLOAD, ReadLane, StoreOptions, Workspace};
use ma_ts::{IndexOptions, MAX_LOST_PICTURES, PacketFormat, TsIndex, detect_format, index};

fn workspace() -> &'static Arc<Workspace> {
    static W: OnceLock<Arc<Workspace>> = OnceLock::new();
    W.get_or_init(|| Arc::new(Workspace::temporary().expect("espace de travail temporaire")))
}

fuzz_target!(|data: &[u8]| {
    let (format, start) = detect_format(data).unwrap_or((PacketFormat::Ts188, 0));
    let src = MemSource::new(data.to_vec());
    let store = workspace()
        .create_store(StoreOptions::default())
        .expect("base de travail");
    let out = TsIndex::new(format, data.len() as u64, store);
    let opts = IndexOptions {
        chunk_size: 16 << 10,
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let mut sink = VecSink::default();
    let _ = index(
        &src,
        start as u64,
        &out,
        &opts,
        &mut sink,
        &AtomicBool::new(false),
    );
    // Lecture de tout ce qui a été publié (table compacte, détail en base, PCR, segments).
    let _ = out.structure();
    let _ = out.progress();
    // Pistes et unités (trames audio, PES, sections) : rangs contigus, toutes écrites.
    for t in out.tracks().expect("pistes en mémoire") {
        let units = out.store().units(t.pid, 0..u64::MAX).unwrap_or_default();
        assert!(
            units.iter().enumerate().all(|(k, u)| u.seq == k as u64),
            "unités du PID {:#x} non contiguës",
            t.pid
        );
        let _ = out.reference_video(t.program);
    }
    // Événements relevés (ID3, SCTE-35) : charge bornée, rangs contigus.
    let events = out
        .store()
        .events(ReadLane::Query, 0, u32::MAX, None)
        .unwrap_or_default();
    assert!(
        events
            .iter()
            .enumerate()
            .all(|(k, e)| e.seq == k as u64 + 1 && e.payload.len() <= MAX_EVENT_PAYLOAD),
        "événements non contigus ou charge non bornée"
    );
    for (pid, _codec) in out.videos() {
        let _ = out.store().pcrs(pid, 0, u64::MAX);
        let _ = out.segments(pid);
        let n = out.with_video(pid, |v| v.published()).unwrap_or(0);
        let mut added = 0;
        for i in 0..n {
            let _ = out.with_video(pid, |v| (v.entry(i), v.decode_idx_of(i)));
            // Toute entrée publiée a son détail (traîne ou base) : jamais `None`, jamais d'erreur.
            let Ok(Some(au)) = out.au(pid, i) else {
                panic!("détail absent : PID {pid:#x}, entrée {i}");
            };
            // La cause d'une image dégradée la précède en ordre de décodage.
            assert!(
                !matches!(au.depends_on, Some(DependsOn::Picture(cause)) if cause >= i),
                "PID {pid:#x}, entrée {i} : dépend de {:?}",
                au.depends_on
            );
            if let Integrity::StartLost(lost) = au.integrity {
                added += usize::from(matches!(lost.why, LostWhy::Nothing | LostWhy::PesStart));
            }
        }
        // Images perdues ajoutées : la borne, puis une par perte, donc une par paquet au plus.
        let packets = data.len() / 188 + 1;
        assert!(
            added <= MAX_LOST_PICTURES as usize + packets,
            "PID {pid:#x} : {added} images perdues ajoutées pour {packets} paquets"
        );
    }
});
