//! Chemins à la demande (`au_syntax`, `au_data` et ses grilles, `PocWalker`) sur les AU d'une
//! entrée, sous des jeux amorcés ou tirés de l'entrée (`ma_fuzz::run_syntax`).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ma_fuzz::run_syntax(data));
