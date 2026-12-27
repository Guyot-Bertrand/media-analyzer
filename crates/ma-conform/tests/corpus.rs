//! Règles `order` et `profile` sur le corpus : rien sur un flux sain, exactement les messages
//! attendus sur les autres. Les fichiers TS sont démultiplexés ici, sans index : une trame y est
//! une entrée à elle seule.

use std::collections::BTreeMap;
use std::path::Path;

use ma_conform::{AuInput, Checker, Enabled, TrackContext, Wrapping};
use ma_core::facts::Sequence;
use ma_core::{Codec, RapKind};
use ma_es::ContainerHdr;
use ma_testkit::{all, corpus_file, public_file, public_streams};
use ma_trace::covers;

/// Flux élémentaire du premier PID vidéo d'un TS de paquets de 188 octets.
fn video_es(ts: &[u8]) -> Vec<u8> {
    let mut pid = None;
    let mut es = Vec::new();
    for p in ts.as_chunks::<188>().0 {
        let this = u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
        let start = p[1] & 0x40 != 0;
        let at = match p[3] >> 4 & 3 {
            1 => 4,
            3 => 5 + usize::from(p[4]),
            _ => continue,
        };
        let Some(mut data) = p.get(at..) else {
            continue;
        };
        if start && data.starts_with(&[0, 0, 1]) && data.len() > 9 {
            if data[3] & 0xF0 == 0xE0 {
                pid.get_or_insert(this);
            }
            if pid == Some(this) {
                data = &data[9 + usize::from(data[8])..];
            }
        }
        if pid == Some(this) {
            es.extend_from_slice(data);
        }
    }
    es
}

/// Messages levés : identifiant, 1re image, nombre d'images et champ.
fn check(codec: Codec, es: &[u8]) -> Vec<(String, u32, u64, Option<&'static str>)> {
    let mut framer = ma_es::framer(codec);
    let mut aus = Vec::new();
    framer.push(es, &mut aus);
    framer.finish(&mut aus);
    assert!(!aus.is_empty(), "aucune access unit");
    let ctx = TrackContext {
        codec,
        wrapping: Wrapping::Ts,
        descriptors: None,
        dovi: None,
    };
    let mut c = Checker::new(&ctx, Enabled::default());
    let mut out = Vec::new();
    // Les faits de la 1re image jugent la séquence, comme dans la passe.
    let end = usize::try_from(aus[0].end).unwrap();
    let start = usize::try_from(aus[0].start).unwrap();
    let facts = ma_es::video_facts(codec, &[], &es[start..end], &ContainerHdr::default());
    if let Some(f) = facts {
        let seq = Sequence {
            index: 0,
            first: 0,
            last: u32::try_from(aus.len() - 1).unwrap(),
        };
        c.sequence(&seq, &f, &mut out);
    }
    for (i, a) in aus.iter().enumerate() {
        let range = usize::try_from(a.start).unwrap()..usize::try_from(a.end).unwrap();
        let au = AuInput {
            decode_idx: u32::try_from(i).unwrap(),
            bytes: &es[range],
            dts: None,
            pts: None,
            rap: RapKind::None,
            random_access: None,
            discontinuity: false,
        };
        c.access_unit(&au, &mut out);
    }
    c.finish(&mut out);
    c.counts()
        .iter()
        .zip(&out)
        .map(|((k, n), f)| {
            assert_eq!((k.rule, k.decode_idx), (f.rule, f.decode_idx));
            let field = f.field.map(|x| x.field);
            (k.rule.def.id.to_owned(), k.decode_idx, *n, field)
        })
        .collect()
}

/// `VCONF.CLEAN.01` est couvert par la passe entière ; ici, les deux sous-familles `order` et
/// `profile`.
#[covers(
    "VCONF.ORDER.01",
    "VCONF.ORDER.02",
    "VCONF.ORDER.03",
    "VCONF.PROFILE.01"
)]
#[test]
fn corpus_gives_exactly_the_expected_messages() {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    let mut wrong = Vec::new();
    for e in all() {
        let codec = match e.codec.as_str() {
            "h264" => Codec::H264,
            "hevc" => Codec::Hevc,
            "mpeg2video" => Codec::Mpeg2,
            _ => continue,
        };
        let judged = e.clean || !e.conf_expects().is_empty();
        let kind = Path::new(&e.file).extension().and_then(|x| x.to_str());
        let ts = kind == Some("ts");
        let raw = matches!(kind, Some("h264" | "hevc" | "m2v"));
        if !judged || e.big || !(ts || raw) {
            continue;
        }
        let bytes = std::fs::read(corpus_file(&e.name)).unwrap();
        let es = if ts { video_es(&bytes) } else { bytes };
        let mut want: Vec<_> = e
            .conf_expects()
            .iter()
            .filter(|x| x.id.starts_with("vid-order-") || x.id.starts_with("vid-profile-"))
            .map(|x| {
                (
                    x.id.clone(),
                    x.frame.unwrap_or(0),
                    x.count,
                    x.field.as_deref(),
                )
            })
            .collect();
        let mut got = check(codec, &es);
        // Un champ que le manifeste ne donne pas n'est pas comparé.
        for g in &mut got {
            if want.iter().any(|w| w.0 == g.0 && w.3.is_none()) {
                g.3 = None;
            }
        }
        want.sort();
        got.sort();
        if got != want {
            wrong.push(format!("{} : {got:?}, attendu {want:?}", e.name));
        }
        *seen
            .entry(if e.clean { "sain" } else { "fautif" })
            .or_default() += 1;
    }
    println!("{seen:?}");
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(seen["sain"] >= 20 && seen["fautif"] >= 8, "{seen:?}");
}

/// Flux de conformité de l'UIT-T : conformes par construction, avec leurs cas rares (ordre des
/// slices libre, slices redondantes, paires de trames, SEI entre deux slices, couches
/// temporelles, profils d'extension de plage).
#[test]
fn itu_conformance_streams_are_silent() {
    let mut wrong = Vec::new();
    for codec in [Codec::H264, Codec::Hevc] {
        for s in public_streams(codec) {
            let es = std::fs::read(public_file(&s.name)).unwrap();
            let got = check(codec, &es);
            if !got.is_empty() {
                wrong.push(format!("{} : {got:?}", s.name));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
