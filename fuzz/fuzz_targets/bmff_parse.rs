//! Arbre des boîtes ISO BMFF (`ma_bmff::read_tree`) sur des octets quelconques : jamais de
//! panique, arbre cohérent et borné par `Limits`, lecture paresseuse égale à l'arbre, chaque
//! constat désigne un nœud (les tâches suivantes y ajoutent la lecture du film et des
//! fragments).
#![no_main]

use std::sync::atomic::AtomicBool;

use libfuzzer_sys::fuzz_target;
use ma_bmff::{Limits, children, read_tree};

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_boxes: 4_096,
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
});
