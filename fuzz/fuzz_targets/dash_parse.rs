//! Lecture d'un MPD (`ma_dash::parse`) sur des octets quelconques : jamais de panique, constats
//! bornés et numéros de ligne dans le texte ; `is_mpd` jamais en panique non plus.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ma_dash::{MAX_FINDINGS_PER_MESSAGE, Url, is_mpd, messages, parse};

fuzz_target!(|data: &[u8]| {
    let _ = is_mpd(data);
    let base = Url::parse("http://h/p/manifest.mpd").expect("base constante");
    if let Ok((mpd, findings)) = parse(data, &base) {
        // Une ligne au plus par octet (UTF-16 : moins encore).
        let lines = u32::try_from(data.len()).unwrap_or(u32::MAX).saturating_add(1);
        for def in messages::MESSAGES {
            let n = findings.iter().filter(|f| f.def.id == def.id).count();
            assert!(n <= MAX_FINDINGS_PER_MESSAGE, "{}", def.id);
        }
        assert!(findings.iter().all(|f| f.pos.line <= lines));
        assert!(mpd.pos.line <= mpd.pos.end_line);
    }
});
