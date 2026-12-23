//! Arbre des boîtes ISO BMFF (`ma_bmff::read_tree`) sur des octets quelconques : jamais de
//! panique, arbre cohérent et borné par `Limits`, lecture paresseuse égale à l'arbre, chaque
//! constat désigne un nœud ; film (`parse_movie`) et échantillons de chaque piste (`samples`,
//! bornés par `Limits`), instants de présentation (`Timeline`) sans débordement ; fragments
//! (`FragmentReader`, avec et sans film) bornés par `Limits`, échantillons d'événements
//! (`parse_event_sample`) sur les octets entiers et sur ceux de chaque échantillon.
#![no_main]

use std::sync::atomic::AtomicBool;

use libfuzzer_sys::fuzz_target;
use ma_bmff::{
    EMSG_DATA_MAX, FragmentReader, Limits, Movie, SampleBudget, Timeline, children,
    parse_event_sample, parse_movie, read_tree, samples,
};

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_boxes: 4_096,
        // Limites basses : les coupes (et leurs constats) sont exercées sur de petites entrées.
        max_box_bytes: 256,
        max_config_bytes: 64,
        max_samples: 512,
        max_tracks: 4,
        max_sample_entries: 2,
        max_parameter_sets: 4,
        max_side_boxes: 2,
        ..Limits::default()
    };
    let cancel = AtomicBool::new(false);
    let len = data.len() as u64;
    let Ok(tree) = read_tree(&data, 0..len, &limits, &cancel) else {
        panic!("une tranche en mémoire ne fait pas échouer la lecture");
    };
    assert!(tree.nodes.len() <= limits.max_boxes as usize);
    // Au plus un constat de fin par région (boîte en faute, taille invalide, limite) et un de
    // profondeur par conteneur coupé.
    assert!(tree.findings.len() <= 2 * tree.nodes.len() + 1);
    for f in &tree.findings {
        if f.path.0.is_empty() {
            assert_eq!(f.def.id, "mp4-box-limit");
        } else {
            assert!(tree.node_at(&f.path).is_some(), "{}", f.path);
        }
    }
    // Lecture arrêtée par `max_boxes` : des filles manquent à l'arbre.
    let complete = tree.nodes.len() < limits.max_boxes as usize;
    for (i, n) in tree.nodes.iter().enumerate() {
        assert!(n.header.offset < len);
        let path = tree.path_of(i as u32);
        assert!(path.0.len() <= usize::from(limits.max_depth));
        let kinds: Vec<_> = path.0.iter().map(|(k, _)| *k).collect();
        let lazy = children(&data, &n.header, &n.state, &kinds, &limits)
            .expect("une tranche en mémoire ne fait pas échouer la lecture");
        if complete {
            let eager: Vec<_> = n
                .children
                .iter()
                .map(|&c| {
                    let c = &tree.nodes[c as usize];
                    (c.header.clone(), c.state.clone())
                })
                .collect();
            assert_eq!(lazy, eager, "{path}");
        }
    }
    let movie = parse_movie(&data, &tree, &limits, &cancel)
        .expect("une tranche en mémoire ne fait pas échouer la lecture");
    assert!(movie.tracks.len() <= limits.max_tracks as usize);
    let resolves = |f: &ma_bmff::Finding| {
        assert!(tree.node_at(&f.path).is_some(), "{}", f.path);
    };
    movie.findings.iter().for_each(resolves);
    let mut budget = SampleBudget::new(&limits);
    let mut total = 0u64;
    for track in &movie.tracks {
        assert!(track.entries.len() <= limits.max_sample_entries as usize);
        assert_eq!(tree.node_at(&track.path), Some(track.node));
        let list = samples(&data, &tree, track, &limits, &mut budget, &cancel)
            .expect("une tranche en mémoire ne fait pas échouer la lecture");
        list.findings.iter().for_each(resolves);
        total += list.samples.len() as u64;
        // Budget commun au film : jamais dépassé.
        assert!(total <= limits.max_samples);
        assert_eq!(budget.remaining(), limits.max_samples - total);
        let tl = Timeline::of(track, movie.timescale);
        for s in &list.samples {
            let _ = tl.common(s.dts, s.cts_offset);
            let _ = tl.raw_presentation(s.dts, s.cts_offset);
            let _ = tl.duration_common(s.dts, s.dts.saturating_add(u64::from(s.duration)));
        }
    }
    fragments(data, Some(&movie), &limits);
    fragments(data, None, &limits);
    event_sample(data, &limits);
});

/// Tous les fragments de `data` : lecture qui avance, bornée par `Limits` (un budget
/// d'échantillons pour tout le lecteur).
fn fragments(data: &[u8], movie: Option<&Movie>, limits: &Limits) {
    let len = data.len() as u64;
    let mut reader = FragmentReader::new(movie);
    let mut at = 0u64;
    let mut total = 0u64;
    while let Some(f) = reader
        .next(&data, at, len, limits, &AtomicBool::new(false))
        .expect("une tranche en mémoire ne fait pas échouer la lecture")
    {
        assert!(f.range.start >= at && f.range.end > at && f.moof_offset >= f.range.start);
        at = f.range.end;
        assert!(f.trafs.len() <= limits.max_tracks as usize);
        assert!(f.sidx.len() <= limits.max_side_boxes as usize);
        assert!(f.emsg.len() <= limits.max_side_boxes as usize);
        assert!(f.emsg.iter().all(|e| e.data.len() <= EMSG_DATA_MAX));
        for t in &f.trafs {
            total += t.samples.len() as u64;
            for s in t.samples.iter().take(16) {
                let start = usize::try_from(s.offset).unwrap_or(usize::MAX);
                let end = start.saturating_add(s.size as usize);
                if let Some(b) = data.get(start..end) {
                    event_sample(b, limits);
                }
            }
        }
    }
    assert!(total <= limits.max_samples);
    if let Some(t) = reader.take_trailing() {
        assert!(t.range.start >= at && t.range.start <= t.range.end);
        assert!(t.emsg.len() <= limits.max_side_boxes as usize);
        assert!(t.sidx.len() <= limits.max_side_boxes as usize);
    }
}

/// Échantillon d'événement : au plus `max_side_boxes` boîtes.
fn event_sample(b: &[u8], limits: &Limits) {
    if let Ok(e) = parse_event_sample(b, limits) {
        assert!(!e.events.is_empty() && e.events.len() <= limits.max_side_boxes as usize);
    }
}
