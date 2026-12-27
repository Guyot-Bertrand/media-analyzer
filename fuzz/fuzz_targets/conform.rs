//! Conformité vidéo : faits de séquence (`video_facts`) et règles (`Checker`) sur les AU d'une
//! entrée, sous des jeux, des temps, des pertes et des descripteurs tirés de l'entrée
//! (`ma_fuzz::run_conform`).
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| ma_fuzz::run_conform(data));
