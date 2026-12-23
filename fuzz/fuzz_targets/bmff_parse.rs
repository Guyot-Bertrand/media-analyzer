//! Arbre des boîtes ISO BMFF (`ma_bmff::read_tree`) sur des octets quelconques : jamais de
//! panique, arbre cohérent et borné par `Limits` (les tâches suivantes y ajoutent la lecture du
//! film et des fragments).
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
    for (i, n) in tree.nodes.iter().enumerate() {
        assert!(n.header.offset < len);
        let path = tree.path_of(i as u32);
        assert!(path.0.len() <= usize::from(limits.max_depth));
        let kinds: Vec<_> = path.0.iter().map(|(k, _)| *k).collect();
        if let Ok(lazy) = children(&data, &n.header, &kinds, &limits) {
            assert!(lazy.len() <= limits.max_boxes as usize);
        }
    }
});
