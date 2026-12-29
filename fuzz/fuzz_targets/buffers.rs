//! Modèles de buffers (T-STD, CPB, DPB, VBV), arrêt et reprise compris, sur des nombres tirés de l'entrée
//! (`ma_fuzz::run_buffers`).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ma_fuzz::run_buffers(data));
