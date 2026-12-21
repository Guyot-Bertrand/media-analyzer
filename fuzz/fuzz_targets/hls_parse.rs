//! Lecture d'une playlist HLS (`ma_hls::parse`) sur un texte quelconque : jamais de panique,
//! constats bornés et numéros de ligne dans le texte.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ma_hls::{MAX_FINDINGS_PER_MESSAGE, Url, messages, parse};

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let base = Url::parse("http://h/p/q/master.m3u8").expect("base constante");
    if let Ok((_, findings)) = parse(&text, &base) {
        let lines = u32::try_from(text.split('\n').count()).unwrap_or(u32::MAX);
        for def in messages::MESSAGES {
            let n = findings.iter().filter(|f| f.def.id == def.id).count();
            assert!(n <= MAX_FINDINGS_PER_MESSAGE + 1, "{}", def.id);
        }
        assert!(findings.iter().all(|f| f.line <= lines));
    }
});
