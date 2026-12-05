//! Lecture différentielle rapide / détaillée des unités HEVC (`ma_fuzz::run`).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ma_fuzz::run::<ma_h265::Context>(data));
