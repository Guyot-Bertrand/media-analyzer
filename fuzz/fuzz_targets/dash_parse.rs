//! Lecture d'un MPD (`ma_dash::parse`) sur des octets quelconques : jamais de panique, constats
//! bornés et numéros de ligne dans le texte ; `is_mpd` jamais en panique non plus ; adressage
//! des segments (`segments`) borné et sans panique, aux extrémités de chaque liste ; contrôles
//! (`check`) sans panique, constats bornés par message ; fenêtre d'un direct (`live_window`) à
//! une heure fixe, sans panique ; constats des `BaseURL` bornés par message ; URL d'un segment
//! bornée (`MAX_URL_BYTES` plus la base) ; liste acceptée : chaque `media` jointe.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ma_dash::{
    AddressingKind, MAX_FINDINGS_PER_MESSAGE, MAX_SEGMENTS_PER_REPRESENTATION, MAX_URL_BYTES,
    RepRef, Url, base_url_findings, check, is_mpd, live_window, messages, parse, parse_datetime,
    segments,
};

fuzz_target!(|data: &[u8]| {
    let _ = is_mpd(data);
    let base = Url::parse("http://h/p/manifest.mpd").expect("base constante");
    if let Ok((mpd, findings)) = parse(data, &base) {
        // Une ligne au plus par octet (UTF-16 : moins encore).
        let lines = u32::try_from(data.len())
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        for def in messages::MESSAGES {
            let n = findings.iter().filter(|f| f.def.id == def.id).count();
            assert!(n <= MAX_FINDINGS_PER_MESSAGE, "{}", def.id);
        }
        assert!(findings.iter().all(|f| f.pos.line <= lines));
        assert!(mpd.pos.line <= mpd.pos.end_line);
        let checked = check(&mpd, &base);
        for def in messages::MESSAGES {
            let n = checked.iter().filter(|f| f.def.id == def.id).count();
            assert!(n <= MAX_FINDINGS_PER_MESSAGE, "{}", def.id);
        }
        let based = base_url_findings(&mpd, &base);
        for def in messages::MESSAGES {
            let n = based.iter().filter(|f| f.def.id == def.id).count();
            assert!(n <= MAX_FINDINGS_PER_MESSAGE, "{}", def.id);
        }
        // Base la plus longue : celle d'un MPD de cette taille (toutes ses `BaseURL`).
        let url_max = (MAX_URL_BYTES + data.len()).saturating_mul(3) + base.as_str().len();
        let reps = mpd.periods.iter().enumerate().flat_map(|(p, period)| {
            period
                .adaptation_sets
                .iter()
                .enumerate()
                .flat_map(move |(s, set)| (0..set.representations.len()).map(move |r| (p, s, r)))
        });
        for (p, s, r) in reps.take(64) {
            let rep = RepRef {
                period: u32::try_from(p).unwrap_or(u32::MAX),
                set: u32::try_from(s).unwrap_or(u32::MAX),
                rep: u32::try_from(r).unwrap_or(u32::MAX),
            };
            if let Ok(now) = parse_datetime("2030-01-01T00:00:00Z")
                && let Some(w) = live_window(&mpd, rep, now)
            {
                let count = w.numbers.end - w.numbers.start;
                assert!(count <= MAX_SEGMENTS_PER_REPRESENTATION);
                if let Ok(it) = segments(&mpd, rep, &base) {
                    let it = it.window(&w.numbers);
                    let _ = (it.get(0), it.uri_shape(), it.constant_duration(), it.room());
                }
            }
            if let Ok(it) = segments(&mpd, rep, &base) {
                assert!(it.len() <= MAX_SEGMENTS_PER_REPRESENTATION);
                // Liste acceptée : chaque `media` se joint à la base (jamais de segment sans URI
                // en silence, re-revue T6 n° 3).
                if it.kind() == AddressingKind::List && !it.is_empty() {
                    let last = it.len() - 1;
                    assert!(
                        (0..it.len().min(4))
                            .chain([last])
                            .all(|k| it.get(k).is_some())
                    );
                }
                for seg in it.iter().take(4).chain(it.get(it.len().saturating_sub(1))) {
                    assert!(seg.uri.as_str().len() <= url_max);
                }
            }
        }
    }
});
