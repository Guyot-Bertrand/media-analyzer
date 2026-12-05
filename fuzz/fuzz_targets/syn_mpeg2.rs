//! Lecture différentielle rapide / détaillée des unités MPEG-2 (`ma_fuzz::run`).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ma_fuzz::run::<ma_mpeg2v::Context>(data));
