//! Règles des paramètres et du flux (hors descripteurs de la PMT) sur le corpus : rien sur un flux sain, exactement les messages
//! attendus sur les autres. Les fichiers TS sont démultiplexés ici, sans index : une trame y est
//! une entrée à elle seule.

use std::collections::BTreeMap;
use std::path::Path;

use ma_conform::{AuInput, Checker, Enabled, SubFamily, TrackContext, Wrapping};
use ma_core::facts::Sequence;
use ma_core::{Codec, RapKind};
use ma_es::ContainerHdr;
use ma_testkit::{all, corpus_file, public_file, public_streams};
use ma_trace::covers;

/// Horodatage de 33 bits d'un en-tête de PES.
fn timestamp(b: &[u8]) -> i64 {
    let v = |i: usize| i64::from(b[i]);
    (v(0) >> 1 & 7) << 30 | v(1) << 22 | (v(2) >> 1) << 15 | v(3) << 7 | v(4) >> 1
}

/// Début d'un PES daté.
struct Pes {
    /// Dans le flux élémentaire.
    at: u64,
    /// En 90 kHz.
    dts: i64,
    pts: i64,
    random_access: bool,
}

type Stamps = Vec<Pes>;

/// Flux élémentaire du premier PID vidéo d'un TS de paquets de 188 octets.
fn video_es(ts: &[u8]) -> (Vec<u8>, Stamps) {
    let mut pid = None;
    let mut es = Vec::new();
    let mut stamps = Vec::new();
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
                // PTS seul : il vaut aussi pour le DTS.
                let at = match data[7] >> 6 {
                    2 => Some(9),
                    3 => Some(14),
                    _ => None,
                };
                if let Some(b) = at.and_then(|at| data.get(at..at + 5)) {
                    let random_access = p[3] & 0x20 != 0 && p[4] > 0 && p[5] & 0x40 != 0;
                    stamps.push(Pes {
                        at: es.len() as u64,
                        dts: timestamp(b),
                        pts: timestamp(&data[9..14]),
                        random_access,
                    });
                }
                data = &data[9 + usize::from(data[8])..];
            }
        }
        if pid == Some(this) {
            es.extend_from_slice(data);
        }
    }
    (es, stamps)
}

/// Messages levés : identifiant, 1re image, nombre d'images et champ.
fn check(
    codec: Codec,
    wrapping: Wrapping,
    enabled: Enabled,
    es: &[u8],
    stamps: &Stamps,
) -> Vec<(String, u32, u64, Option<&'static str>)> {
    let mut framer = ma_es::framer(codec);
    let mut aus = Vec::new();
    framer.push(es, &mut aus);
    framer.finish(&mut aus);
    assert!(!aus.is_empty(), "aucune access unit");
    let ctx = TrackContext {
        codec,
        wrapping,
        descriptors: None,
        dovi: None,
    };
    let mut c = Checker::new(&ctx, enabled);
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
    let mut stamps = stamps.iter().peekable();
    for (i, a) in aus.iter().enumerate() {
        // Le temps d'un PES est celui de la 1re access unit qui y commence.
        let (mut dts, mut pts, mut random_access) = (None, None, None);
        // Un octet nul qui finit le PES précédent ouvre son code de début : elle commence au préfixe.
        let bytes = &es[usize::try_from(a.start).unwrap()..usize::try_from(a.end).unwrap()];
        let zeros = bytes.iter().take_while(|b| **b == 0).count() as u64;
        let begins = a.start + zeros.saturating_sub(2);
        while let Some(s) = stamps.next_if(|s| s.at <= begins) {
            (dts, pts) = (Some(s.dts), Some(s.pts));
            random_access = Some(s.random_access);
        }
        let au = AuInput {
            decode_idx: u32::try_from(i).unwrap(),
            bytes,
            dts,
            pts,
            rap: RapKind::None,
            random_access,
            discontinuity: false,
            new_time_base: false,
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

/// `VCONF.CLEAN.01` est couvert par la passe entière ; ici, les sous-familles `order`, `profile`,
/// `level`, `output`, `hdr` et `systems` (AUD).
#[covers(
    "VCONF.ORDER.01",
    "VCONF.ORDER.02",
    "VCONF.ORDER.03",
    "VCONF.PROFILE.01",
    "VCONF.LEVEL.01",
    "VCONF.LEVEL.02",
    "VCONF.LEVEL.03",
    "VCONF.OUTPUT.01",
    "VCONF.HDR.01",
    "VCONF.SYS.01"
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
        let (es, stamps) = if ts {
            video_es(&bytes)
        } else {
            (bytes, Vec::new())
        };
        let mut want: Vec<_> = e
            .conf_expects()
            .iter()
            .filter(|x| !x.id.starts_with("vid-dvb-"))
            .map(|x| {
                (
                    x.id.clone(),
                    x.frame.unwrap_or(0),
                    x.count,
                    x.field.as_deref(),
                )
            })
            .collect();
        let wrapping = if ts { Wrapping::Ts } else { Wrapping::Raw };
        let mut got = check(codec, wrapping, Enabled::default(), &es, &stamps);
        // Une image ou un champ que le manifeste ne donne pas n'est pas comparé.
        let unplaced = |id: &str| {
            let mut expected = e.conf_expects().iter();
            expected.any(|x| x.id == id && x.frame.is_none())
        };
        for g in &mut got {
            if want.iter().any(|w| w.0 == g.0 && w.3.is_none()) {
                g.3 = None;
            }
            if unplaced(&g.0) {
                g.1 = 0;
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

/// Points d'accès, règles DVB actives : ce que le manifeste attend sur les fichiers qui les citent. Il
/// ne dit rien des autres règles DVB (couleur, format), qui n'y sont pas comparées.
#[covers("VCONF.DVB.02", "VCONF.DVB.03")]
#[test]
fn corpus_gives_the_expected_dvb_access_points() {
    let enabled = Enabled::none().with(SubFamily::Dvb, true);
    let mut seen = 0;
    for e in all() {
        let expects = e.conf_expects();
        let mut want: Vec<_> = expects
            .iter()
            .filter(|x| x.id.starts_with("vid-dvb-"))
            .map(|x| (x.id.clone(), x.count))
            .collect();
        if want.is_empty() {
            continue;
        }
        let codec = match e.codec.as_str() {
            "h264" => Codec::H264,
            "hevc" => Codec::Hevc,
            _ => Codec::Mpeg2,
        };
        let (es, stamps) = video_es(&std::fs::read(corpus_file(&e.name)).unwrap());
        let mut got: Vec<_> = check(codec, Wrapping::Ts, enabled, &es, &stamps)
            .into_iter()
            .filter(|g| g.0.contains("-rap"))
            .map(|g| {
                let first = expects.iter().find(|x| x.id == g.0).and_then(|x| x.frame);
                assert!(first.is_none_or(|f| f == g.1), "{} : {g:?}", e.name);
                (g.0, g.2)
            })
            .collect();
        want.sort();
        got.sort();
        assert_eq!(got, want, "{}", e.name);
        seen += 1;
    }
    assert!(seen >= 3, "{seen}");
}

/// Flux de conformité de l'UIT-T : conformes par construction, avec leurs cas rares (ordre des
/// slices libre, slices redondantes, paires de trames, SEI entre deux slices, couches
/// temporelles, profils d'extension de plage). Deux flux H.264 annoncent des vecteurs plus longs que
/// ceux de leur niveau, ce qui n'est qu'un majorant : `vid-level-mv` est donc une information.
#[test]
fn itu_conformance_streams_are_silent() {
    let (mut wrong, mut wide) = (Vec::new(), Vec::new());
    for codec in [Codec::H264, Codec::Hevc] {
        for s in public_streams(codec) {
            let es = std::fs::read(public_file(&s.name)).unwrap();
            let mut got = check(codec, Wrapping::Raw, Enabled::default(), &es, &Vec::new());
            let all = got.len();
            got.retain(|g| g.0 != "vid-level-mv");
            if got.len() != all {
                wide.push(s.name.clone());
            }
            if !got.is_empty() {
                wrong.push(format!("{} : {got:?}", s.name));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(wide, ["CVSE2_Sony_B", "CVSEFDFT3_Sony_E"]);
}
