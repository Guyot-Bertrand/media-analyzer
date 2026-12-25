//! Arbre des boîtes ISO BMFF (`ma_bmff::read_tree`) sur des octets quelconques : jamais de
//! panique, arbre cohérent et borné par `Limits`, lecture paresseuse égale à l'arbre, chaque
//! constat désigne un nœud ; film (`parse_movie`) et échantillons de chaque piste (`samples`,
//! bornés par `Limits`), instants de présentation (`Timeline`) sans débordement ; fragments
//! (`FragmentReader`, avec et sans film) bornés par `Limits`, échantillons d'événements
//! (`parse_event_sample`) sur les octets entiers et sur ceux de chaque échantillon ; champs de
//! chaque boîte (`decode_fields`, page bornée par `MAX_TABLE_PAGE`, texte et données bornés) et
//! pages d'octets (`hex_page`) ; nœud de chaque offset (`node_starting_at`), boîtes qui déclarent
//! (`SampleEntry::decl`, `Traf::flag_source`) ; `sidx` entier lu par `read_sidx` en tête des
//! octets et à chaque nœud (fin = offset + taille, toutes les références présentes).
#![no_main]

use std::sync::atomic::AtomicBool;

use libfuzzer_sys::fuzz_target;
use ma_bmff::{
    BYTES_HEAD, BoxTree, DecodeContext, EMSG_DATA_MAX, FieldValue, FragmentReader, HEX_PAGE,
    Limits, MAX_TABLE_PAGE, Movie, ReadError, SampleBudget, TEXT_MAX, Timeline, children,
    decode_fields, hex_page, parse_event_sample, parse_movie, read_sidx, read_tree, samples,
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
        // Nœuds dans l'ordre du fichier, offsets distincts.
        assert_eq!(tree.node_starting_at(n.header.offset), Some(i as u32));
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
        // Boîtes déclarantes : des nœuds de l'arbre.
        for e in &track.entries {
            let d = e.decl;
            for o in [d.pasp, d.colr, d.btrt, d.esds].into_iter().flatten() {
                assert!(tree.node_starting_at(o).is_some());
            }
        }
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
    fields(data, &tree, &limits);
    sidx(data, &tree);
    fragments(data, Some(&movie), &limits);
    fragments(data, None, &limits);
    event_sample(data, &limits);
});

/// `sidx` entier en tête des octets et au début de chaque nœud : jamais de panique, la boîte tient
/// dans les octets donnés et garde toutes ses références.
fn sidx(data: &[u8], tree: &BoxTree) {
    let starts = std::iter::once(0).chain(tree.nodes.iter().map(|n| n.header.offset));
    for at in starts.take(257) {
        let Some(b) = usize::try_from(at).ok().and_then(|i| data.get(i..)) else {
            continue;
        };
        if let Some(s) = read_sidx(b, at) {
            assert!(s.end > at && s.end - at <= b.len() as u64);
            assert!(s.refs.len() * 12 < b.len());
        }
    }
}

/// Champs de chaque boîte (au plus 256) : deux pages, jamais d'erreur autre qu'une structure
/// invalide, lignes et valeurs bornées ; une page d'octets.
fn fields(data: &[u8], tree: &BoxTree, limits: &Limits) {
    let page = u64::from(MAX_TABLE_PAGE);
    let bounded = |v: &FieldValue| match v {
        FieldValue::Text(s) => assert!(s.len() <= 3 * TEXT_MAX),
        FieldValue::Bytes { head, .. } => assert!(head.len() <= BYTES_HEAD),
        _ => {}
    };
    for (i, n) in tree.nodes.iter().enumerate().take(256) {
        // Parent lu dans l'arbre, et sans parent ; taille d'IV donnée ou non.
        let parent = n.parent.map(|p| tree.nodes[p as usize].header.kind);
        let ctx = [
            DecodeContext {
                parent,
                iv_size: None,
            },
            DecodeContext {
                parent: None,
                iv_size: Some((i % 3 * 8) as u8),
            },
        ];
        for (ctx, pages) in ctx.iter().zip([0..u64::MAX, 3..5]) {
            match decode_fields(&n.header, &data, ctx, pages.clone(), limits) {
                Ok(Some(d)) => {
                    d.fields.iter().for_each(|f| bounded(&f.value));
                    if let Some(t) = &d.table {
                        assert!(t.rows.len() as u64 <= page.min(pages.end - pages.start));
                        for r in &t.rows {
                            assert_eq!(r.len(), t.columns.len());
                            r.iter().for_each(bounded);
                        }
                    }
                }
                Ok(None) | Err(ReadError::Invalid) => {}
                Err(e) => panic!("une tranche en mémoire ne fait pas échouer la lecture : {e}"),
            }
        }
        let b = hex_page(&n.header, &data, 0, HEX_PAGE)
            .expect("une tranche en mémoire ne fait pas échouer la lecture");
        assert!(b.len() <= HEX_PAGE as usize);
    }
}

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
            for i in 0..=t.samples.len() as u32 {
                assert!(t.flag_source(i).1 < len);
            }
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
