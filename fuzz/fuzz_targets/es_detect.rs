//! Détection d'un flux élémentaire vidéo brut par son contenu (`detect_es`) sur une tête
//! quelconque : jamais de panique.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ma_es::detect_es;

fuzz_target!(|data: &[u8]| {
    let _ = detect_es(data);
});
