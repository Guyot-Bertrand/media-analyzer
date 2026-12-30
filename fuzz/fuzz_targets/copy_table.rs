//! Table de correspondance d'une copie locale (`ma_open::ott::copy::table`) sur des octets
//! quelconques : jamais de panique ; toute table acceptée se réécrit et se relit à l'identique,
//! et son en-tête seul se lit pareil.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ma_open::ott::copy::table::{Read, read, read_head, write};

fuzz_target!(|data: &[u8]| {
    let head = read_head(data);
    let Read::Good(table) = read(data) else {
        return;
    };
    assert_eq!(head, Read::Good(table.head.clone()));
    let mut out = Vec::new();
    write(&table, &mut out).expect("table acceptée, donc écrite");
    assert_eq!(read(out.as_slice()), Read::Good(table));
});
