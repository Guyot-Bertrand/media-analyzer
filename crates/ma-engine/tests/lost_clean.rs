//! Images perdues (M8f-bis) : aucune sur ce que le corpus a de sain ; et chaque message, chaque raison et chaque
//! compte, levés pour de vrai.

// Positions et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_core::{Codec, CountDoubt, Integrity, LostCount, LostWhy};
use ma_open::ott::{open_dash_manifest, open_manifest};
use ma_open::{
    FsResolver, Launch, Location, MediaFile, OpenOptions, Registry, Resolver, VariantInput,
    VariantRef,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, Workspace};
use ma_testkit::cut::{
    coded_pictures, cut_before, drop_packets, first_pmt_after, picture_map, pmt_after, split_heads,
};
use ma_testkit::tstd_mux::VIDEO_PID;
use ma_testkit::{
    CorpusEntry, all, corpus_file, corpus_file_if_present, public_file, public_streams,
};
use ma_trace::covers;

#[path = "../../ma-open/tests/common/made.rs"]
mod made;
use made::{open, open_with, wait_indexed};

/// Messages de l'étape. `new_messages_are_the_ones_listed` tient la liste contre celle de `ma-ts`.
const NEW: [&str; 6] = [
    "ts-capture-starts-mid-picture",
    "ts-picture-missing",
    "ts-picture-missing-about",
    "ts-picture-missing-unknown",
    "ts-picture-start-lost",
    "ts-pictures-before-pmt",
];

/// Ce que l'index dit de perdu.
#[derive(Debug, Default, PartialEq, Eq)]
struct Lost {
    /// Entrées au début perdu : vidéo, rang de décodage.
    entries: Vec<(u32, u32)>,
    /// Images abîmées, sans les précédentes.
    damaged: usize,
    /// Images dont une cause est nommée.
    caused: usize,
    /// Nombre de chacun des messages de [`NEW`].
    messages: BTreeMap<String, usize>,
}

/// Rend aussi l'intégrité des entrées au début perdu, et le nombre d'images lues.
fn lost(media: &dyn MediaFile) -> (Lost, Vec<Integrity>, usize) {
    let (mut out, mut kinds, mut seen) = (Lost::default(), Vec::new(), 0);
    for v in media.videos() {
        let index = media.index_source(v.id).expect("index");
        for i in 0..index.len() {
            let info = media.frame_info(v.id, i).expect("base").expect("image");
            assert_eq!(info.entry.start_lost, info.integrity.is_start_lost());
            seen += 1;
            out.caused += usize::from(info.depends_on.is_some());
            out.damaged += usize::from(info.integrity == Integrity::Damaged);
            if info.integrity.is_start_lost() {
                out.entries.push((v.id, i));
                kinds.push(info.integrity);
            }
        }
    }
    let store = media.store();
    store.flush().expect("base");
    let all = MessageFilter::default();
    let rows = store
        .messages(&all, PageFrom::Start, 100_000)
        .expect("messages");
    for m in rows.into_iter().filter(|m| NEW.contains(&m.id.as_str())) {
        *out.messages.entry(m.id).or_default() += 1;
    }
    media.close();
    (out, kinds, seen)
}

// ------------------------------------------------------------------ rien sur ce qui est sain

/// Fichier dont des octets de la vidéo manquent pour de vrai.
struct Cut {
    name: &'static str,
    /// Cases d'images perdues : rangs de décodage.
    entries: &'static [u32],
    /// Images abîmées, puis images dont une cause est nommée.
    harmed: (usize, usize),
}

/// Les seuls écarts admis, avec leur preuve. Pour un fichier seul, [`missing_packets`] la refait : un lecteur
/// naïf, écrit à part, voit les paquets perdus ou marqués en erreur. Aucun de ces fichiers n'est tenu pour sain.
const CUTS: [Cut; 6] = [
    // Injecteur, « drop » à 12 s : un paquet de la vidéo retiré, au milieu d'une image.
    Cut {
        name: "tr_cc",
        entries: &[],
        harmed: (1, 24),
    },
    // Injecteur, « tei » à 2 s : un paquet de la vidéo marqué en erreur, au milieu d'une image.
    Cut {
        name: "tr_tei",
        entries: &[],
        harmed: (1, 24),
    },
    // Injecteur, « drop » à 14,1 s : le paquet retiré portait un PCR ; aucune image ne dépend de celle qu'il abîme.
    Cut {
        name: "tr_pcr",
        entries: &[],
        harmed: (1, 0),
    },
    // Injecteur, défauts en masse : presque chaque image perd des paquets, mais son début reste lu.
    Cut {
        name: "tr_flood",
        entries: &[],
        harmed: (248, 238),
    },
    Cut {
        name: "tr_flood_5m",
        entries: &[],
        harmed: (5748, 5518),
    },
    // Segment 3 de la variante 0 absent du dossier (`[[file.hls_fault]]`, « removed ») : aucune case ;
    // compteur de la vidéo avancé de 5 au segment 5 : l'image d'avant est abîmée.
    Cut {
        name: "hls_ts_faults",
        entries: &[],
        harmed: (1, 0),
    },
];

/// Paquets de la vidéo qui manquent ou sont en erreur, vus par le seul compteur de continuité (H.222.0 §2.4.3.3)
/// d'un TS de 188 octets : un doublon et une discontinuité annoncée sont permis.
fn missing_packets(ts: &[u8]) -> usize {
    let (mut last, mut repeated, mut missing) = (None, false, 0);
    for p in ts.as_chunks::<188>().0 {
        let pid = u16::from_be_bytes([p[1], p[2]]) & 0x1FFF;
        if p[0] != 0x47 || pid != VIDEO_PID {
            continue;
        }
        if p[1] & 0x80 != 0 {
            missing += 1;
            continue;
        }
        if p[3] & 0x10 == 0 {
            continue;
        }
        let cc = p[3] & 15;
        let announced = p[3] & 0x20 != 0 && p[4] > 0 && p[5] & 0x80 != 0;
        let same = last == Some(cc) && !repeated;
        let next = last.is_none_or(|l: u8| (l + 1) & 15 == cc);
        missing += usize::from(!(announced || same || next));
        (last, repeated) = (Some(cc), same);
    }
    missing
}

/// `name` n'a rien de perdu, ou exactement ce que [`CUTS`] en dit.
fn check(name: &str, media: &dyn MediaFile) {
    let (lost, _, seen) = lost(media);
    assert!(seen > 0, "{name} : aucune image");
    let Some(cut) = CUTS.iter().find(|c| c.name == name) else {
        assert_eq!(lost, Lost::default(), "{name}");
        return;
    };
    let entries: Vec<u32> = lost.entries.iter().map(|e| e.1).collect();
    assert_eq!(entries, cut.entries, "{name}");
    assert_eq!((lost.damaged, lost.caused), cut.harmed, "{name}");
    let said: usize = lost.messages.values().sum();
    assert_eq!(said, cut.entries.len(), "{name} : {:?}", lost.messages);
}

fn check_file(name: &str, path: &Path) {
    if CUTS.iter().any(|c| c.name == name) {
        let missing = missing_packets(&std::fs::read(path).unwrap());
        assert!(missing > 0, "{name} : aucun paquet ne manque");
    }
    check(name, open_with(path, Arc::new(FsResolver)).as_ref());
}

/// Toutes les entrées du corpus : aucune image au début perdu, aucune image abîmée, aucune cause, aucun message de
/// l'étape, hors des coupes prouvées.
mod clean_corpus_has_no_lost_picture {
    use super::*;

    fn is(e: &CorpusEntry, extension: &str) -> bool {
        Path::new(&e.file)
            .extension()
            .is_some_and(|x| x == extension)
    }

    #[covers("LOST.PIC.02", "LOST.PIC.03")]
    #[test]
    fn transport_streams() {
        let small = all().iter().filter(|e| !e.big && is(e, "ts"));
        let mut seen = 0;
        for e in small {
            check_file(&e.name, &corpus_file(&e.name));
            seen += 1;
        }
        assert!(seen >= 80, "{seen}");
    }

    #[covers("LOST.PIC.02", "LOST.PIC.03")]
    #[test]
    fn manifests() {
        let mut seen = 0;
        for e in all().iter().filter(|e| is(e, "m3u8") || is(e, "mpd")) {
            check(&e.name, variant(&corpus_file(&e.name)).as_ref());
            seen += 1;
        }
        assert!(seen >= 20, "{seen}");
    }

    /// Le corpus public n'a pas de TS : ses flux élémentaires passent par le même contrôle.
    #[covers("LOST.PIC.03")]
    #[test]
    fn public_streams_of_the_itu() {
        for codec in [Codec::H264, Codec::Hevc] {
            for s in public_streams(codec) {
                check_file(&s.name, &public_file(&s.name));
            }
        }
    }

    /// Un gros fichier. Absent, l'essai échoue : rien n'aurait été contrôlé.
    fn big(name: &str) {
        let path = corpus_file_if_present(name).unwrap_or_else(|| {
            panic!("{name} absent : non contrôlé (cargo xtask corpus gen --big)")
        });
        check_file(name, &path);
    }

    const BIG: [&str; 4] = ["uhd_big", "mpts_long", "ts_cbr25_loop", "tr_flood_5m"];

    macro_rules! big {
        ($($name:ident: $n:expr),*) => {$(
            #[covers("LOST.PIC.03")]
            #[test]
            fn $name() {
                big(BIG[$n]);
            }
        )*};
    }
    big!(big_uhd: 0, big_programs: 1, big_loop: 2, big_flood: 3);

    #[test]
    fn every_big_file_has_its_test() {
        let there = all().iter().filter(|e| e.big && is(e, "ts"));
        let there: BTreeSet<_> = there.map(|e| e.name.as_str()).collect();
        assert_eq!(there, BIG.into());
    }
}

/// Première variante du manifeste local `path`, indexée.
fn variant(path: &Path) -> Box<dyn MediaFile> {
    let ws = Arc::new(Workspace::temporary().expect("espace"));
    let cancel = Arc::new(AtomicBool::new(false));
    let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
    let at = Location::File(path.to_path_buf());
    let dash = path.extension().is_some_and(|e| e == "mpd");
    let manifest = if dash {
        open_dash_manifest(&at, &resolver, &cancel)
    } else {
        open_manifest(&at, &resolver, &cancel)
    }
    .expect("manifeste");
    let input = VariantInput {
        resolver,
        cache: ws.create_seg_cache().expect("cache"),
        cancel,
        workspace: Arc::clone(&ws),
        reconstructed: None,
        dash_indexes: dash.then(Arc::default),
    };
    let store = ws.create_store(StoreOptions::default()).expect("base");
    let media = Registry::mvp_opts(OpenOptions {
        syntax: Launch::OnDemand,
        ..OpenOptions::default()
    })
    .open_variant(&manifest, VariantRef::Variant(0), input, store)
    .unwrap_or_else(|e| panic!("{} : {e}", path.display()));
    wait_indexed(media.as_ref());
    media
}

// ------------------------------------------------------------------ chaque message, levé

/// Images MPEG-2 codées en trames, de ces durées (90 kHz).
fn frames(n: usize, duration: impl Fn(usize) -> i64) -> Vec<u8> {
    coded_pictures((0..n).map(|i| (false, duration(i))))
}

/// `ts` sans les images `gone`.
fn without(ts: &[u8], gone: std::ops::Range<usize>) -> Vec<u8> {
    let map = picture_map(ts, VIDEO_PID);
    let packets: Vec<u64> = map[gone].iter().flat_map(|p| p.packets.clone()).collect();
    assert!(
        !packets.len().is_multiple_of(16),
        "perte invisible au compteur"
    );
    drop_packets(ts, &packets)
}

/// Une perte au milieu d'une image d'un PES à deux images, puis le PES suivant perdu : on ne sait pas de quel
/// côté l'image manque.
fn two_losses() -> Vec<u8> {
    let ts = std::fs::read(corpus_file("h264_720p_pes_grouped")).unwrap();
    let map = picture_map(&ts, VIDEO_PID);
    let packet = |n: u64| &ts[n as usize * 188..][..188];
    let opens = |k: usize| packet(map[k].packets[0])[1] & 0x40 != 0;
    let pes = |k: usize| -> Vec<u64> {
        (map[k].packets[0]..map[k + 2].packets[0])
            .filter(|&n| u16::from_be_bytes([packet(n)[1], packet(n)[2]]) & 0x1FFF == VIDEO_PID)
            .collect()
    };
    let k = (30..map.len() - 6)
        .find(|&k| {
            opens(k) && opens(k + 2) && opens(k + 4) && (1..15).contains(&(pes(k + 2).len() % 16))
        })
        .expect("deux PES de suite");
    let own = &map[k].packets;
    drop_packets(&ts, &[&[own[own.len() / 2]], &pes(k + 2)[..]].concat())
}

/// Un flux par cas : ce qu'on lui a fait.
fn damaged_streams() -> Vec<(&'static str, Vec<u8>)> {
    let plain = frames(60, |_| 3600);
    let map = picture_map(&plain, VIDEO_PID);
    let split = split_heads(&plain, VIDEO_PID);
    let heads = picture_map(&split, VIDEO_PID);
    let slice = heads[20].packets.iter();
    let slice: Vec<u64> = slice
        .copied()
        .skip(1)
        .take_while(|&n| n <= heads[20].first_slice)
        .collect();
    let film = frames(60, |i| if i % 2 == 0 { 4505 } else { 3003 });
    let irregular = frames(60, |i| [1500, 3000, 9000, 3600][i % 4]);
    vec![
        ("début de tranche perdu", drop_packets(&split, &slice)),
        (
            "début de PES perdu",
            drop_packets(&plain, &[map[20].packets[0]]),
        ),
        ("image perdue", without(&plain, 20..21)),
        (
            "coupe dans une image",
            cut_before(&plain, map[20].packets[2]),
        ),
        (
            "PMT après le début d'une image",
            pmt_after(&plain, map[20].packets[2]),
        ),
        (
            "PMT aussitôt après le début d'une image",
            // Le flux synthétique commence par 0,5 s sans vidéo.
            first_pmt_after(
                &plain[map[0].packets[0] as usize * 188..],
                map[2].packets[2] - map[0].packets[0],
            ),
        ),
        ("11 s perdues", without(&frames(400, |_| 3600), 30..305)),
        (
            "deux fichiers bout à bout",
            [&without(&plain, 59..60)[..], &plain[..]].concat(),
        ),
        ("3:2, deux images perdues", without(&film, 21..23)),
        ("cadence variable", without(&irregular, 21..24)),
        ("deux pertes", two_losses()),
    ]
}

/// Nom de la raison et du compte ; une variante nouvelle ne compile pas sans son nom.
fn names(integrity: Integrity) -> Option<[&'static str; 2]> {
    let Integrity::StartLost(lost) = integrity else {
        return None;
    };
    let why = match lost.why {
        LostWhy::SliceStart => "SliceStart",
        LostWhy::PesStart => "PesStart",
        LostWhy::Nothing => "Nothing",
        LostWhy::CaptureStart => "CaptureStart",
        LostWhy::BeforePmt => "BeforePmt",
        LostWhy::NearPmt => "NearPmt",
    };
    let count = match lost.count {
        LostCount::One => "One",
        LostCount::About(_) => "About",
        LostCount::Unknown(CountDoubt::ClockBreak) => "ClockBreak",
        LostCount::Unknown(CountDoubt::VariableRate) => "VariableRate",
        LostCount::Unknown(CountDoubt::UnequalDurations) => "UnequalDurations",
        LostCount::Unknown(CountDoubt::SeveralLosses) => "SeveralLosses",
    };
    Some([why, count])
}

#[covers("LOST.PIC.01", "LOST.PIC.02", "LOST.PIC.03", "LOST.MSG.01")]
#[test]
fn every_message_is_raised() {
    let (mut said, mut found) = (BTreeSet::new(), BTreeSet::new());
    for (what, ts) in damaged_streams() {
        let (lost, kinds, _) = lost(open("t.ts", &ts).media.as_ref());
        assert!(!lost.messages.is_empty(), "{what} : aucun message");
        assert!(!kinds.is_empty(), "{what} : aucune entrée");
        said.extend(lost.messages.into_keys());
        found.extend(kinds.into_iter().filter_map(names).flatten());
    }
    assert_eq!(said, NEW.map(String::from).into());
    // Toutes les valeurs que la base sait écrire.
    let codes =
        (0..=u8::MAX).flat_map(|c| (0..=8).filter_map(move |d| Integrity::from_parts(c, 0, d)));
    let every: BTreeSet<_> = codes.filter_map(names).flatten().collect();
    assert_eq!(every.len(), 12);
    assert_eq!(found, every);
}

#[test]
fn new_messages_are_the_ones_listed() {
    let ours = |id: &&str| id.starts_with("ts-picture") || id.starts_with("ts-capture");
    let all = ma_ts::MESSAGES.iter().map(|m| m.id);
    let all: BTreeSet<_> = all.filter(ours).collect();
    assert_eq!(all, NEW.into());
}
