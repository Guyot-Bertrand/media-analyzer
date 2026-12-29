//! Instants d'arrivée, cadence, audio et règles d'horodatage, sur des nombres tirés de l'entrée
//! (`ma_fuzz::run_timing`).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ma_fuzz::run_timing(data));
