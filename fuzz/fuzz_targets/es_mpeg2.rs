//! Découpage en unités d'accès d'un flux élémentaire Mpeg2, en blocs de tailles variées, avec des
//! pertes et des débuts de PES.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ma_core::Codec;
use ma_es::{AuBoundary, framer};

/// Access units non vides, qui se suivent sans se recouvrir ; `end` : fin de la dernière.
fn check(out: &[AuBoundary], end: &mut u64) {
    for a in out {
        assert!(*end <= a.start && a.start < a.end);
        *end = a.end;
    }
}

fuzz_target!(|data: &[u8]| {
    // Le 1er octet choisit la taille des blocs : les frontières de bloc tombent partout.
    let Some((&sel, rest)) = data.split_first() else {
        return;
    };
    let chunk = usize::from(sel) % 251 + 1;
    let mut f = framer(Codec::Mpeg2);
    let mut out = Vec::new();
    let mut end = 0;
    for part in rest.chunks(chunk) {
        // Le 1er octet du bloc décide aussi : perte, début de PES, ou rien (le plus souvent).
        match part[0] % 16 {
            7 => f.lose(),
            0 | 3 => f.pes_start(),
            _ => {}
        }
        f.push(part, &mut out);
        check(&out, &mut end);
        out.clear();
    }
    f.finish(&mut out);
    check(&out, &mut end);
});
