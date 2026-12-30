//! Image au début perdu et vrai décodeur : elle n'est ni lue ni envoyée, et les images qui n'en
//! dépendent pas se décodent comme dans le fichier intact, chacune sous son numéro incrusté.

mod common;

use std::sync::Arc;

use common::{band, code_of, navigator, never, quiet_ffmpeg};
use ma_decode::{AuSource, DecodeErrorKind, DecodeEvent, FrameError, ModePref, NotDecodable};
use ma_testkit::cut::{SourcePicture, drop_packets, picture_map, split_heads};
use ma_testkit::tstd_mux::VIDEO_PID;
use ma_testkit::{corpus_file, manifest, require_vaapi};
use ma_ts::{DependsOn, TsAuSource};

/// Source du flux `ts`, écrit dans un fichier temporaire (rendu : il vit autant que la source).
fn source_of(ts: &[u8]) -> (tempfile::TempDir, Arc<TsAuSource>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut.ts");
    std::fs::write(&path, ts).unwrap();
    let store = Arc::new(ma_store::Workspace::temporary().unwrap())
        .create_store(ma_store::StoreOptions::default())
        .unwrap();
    let src = Arc::new(TsAuSource::open_in(&path, store).unwrap());
    (dir, src)
}

/// Paquets de `p` à retirer : du 2e à celui du début de tranche (l'en-tête du PES reste), ou tous.
fn gone(p: &SourcePicture, all: bool) -> Vec<u64> {
    if all {
        return p.packets.clone();
    }
    let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
    p.packets[1..=slice].to_vec()
}

fn check_around(name: &str, ts: &[u8], p: &SourcePicture, all: bool, pref: ModePref) {
    let what = format!(
        "{name}, image {} ({}), tout : {all}, {pref:?}",
        p.decode, p.kind
    );
    let (_dir, src) = source_of(&drop_packets(ts, &gone(p, all)));
    let info = |pres: u32| {
        let d = src.decode_idx_of(pres).unwrap();
        src.au_info(d).unwrap().unwrap()
    };
    let lost: Vec<u32> = (0..src.len())
        .filter(|&d| src.entry(d).unwrap().start_lost)
        .collect();
    assert_eq!(lost, [p.decode], "{what}");
    let m = manifest(name);
    let vp = band(m.dims());
    let mut nav = navigator(src.clone(), pref);
    let mut free = 0;
    for pres in (0..src.len()).chain((0..src.len()).rev()) {
        let au = info(pres);
        let got = nav.frame(pres, vp, None, &never);
        if pres == p.pres {
            assert_eq!(
                got.unwrap_err(),
                FrameError::NotDecodable {
                    pres_idx: pres,
                    reason: NotDecodable::StartLost
                },
                "{what}"
            );
        } else if au.depends_on.is_none() && !au.damaged {
            free += 1;
            let f = got.unwrap_or_else(|e| panic!("{what} : image {pres} : {e}"));
            assert_eq!(code_of(&f, vp), Some(pres % m.code_modulo), "{what}");
            assert!(!f.corrupt, "{what} : image {pres}");
        } else {
            // Dépendante : le décodeur la rend ou non, sans autre échec.
            match got {
                Ok(f) => assert_eq!(f.pres_idx, pres),
                Err(FrameError::Decoder(e)) => {
                    assert_eq!(
                        e.kind,
                        DecodeErrorKind::InvalidData,
                        "{what} : image {pres}"
                    );
                }
                Err(e) => panic!("{what} : image {pres} : {e}"),
            }
        }
    }
    assert!(free > src.len(), "{what} : {free} images sans dépendance");
    for e in nav.take_events() {
        match e {
            DecodeEvent::CorruptAu { decode_idx, .. } => {
                assert_ne!(
                    decode_idx, p.decode,
                    "{what} : image perdue prise pour un échec"
                );
            }
            other => panic!("{what} : {other:?}"),
        }
    }
}

#[ma_trace::covers("LOST.UI.02")]
#[test]
fn neighbours_decode_as_before() {
    quiet_ffmpeg();
    let mut prefs = vec![ModePref::SoftwareOnly];
    if require_vaapi() {
        prefs.push(ModePref::Auto);
    }
    for name in [
        "h264_720p_nob",
        "h264_720p_closed",
        "h264_720p_recovery",
        "hevc_720p_open_gop",
        "mpeg2_576i_closed",
    ] {
        let ts = split_heads(&std::fs::read(corpus_file(name)).unwrap(), VIDEO_PID);
        let map = picture_map(&ts, VIDEO_PID);
        let mut tried = 0;
        for kind in ['I', 'P', 'B'] {
            for all in [false, true] {
                let Some(p) = map[map.len() / 3..map.len() - 1]
                    .iter()
                    .find(|p| p.kind == kind && !gone(p, all).len().is_multiple_of(16))
                else {
                    continue;
                };
                tried += 1;
                for &pref in &prefs {
                    check_around(name, &ts, p, all, pref);
                }
            }
        }
        assert!(tried >= 4, "{name}");
    }
}

/// CRA perdue : ses RASL dépendent d'elle, pas d'une perte antérieure au point d'accès d'avant, et ne
/// sont jamais dites « avant le premier point d'accès ».
#[ma_trace::covers("LOST.UI.02")]
#[test]
fn heads_of_a_lost_cra_miss_it() {
    quiet_ffmpeg();
    let name = "hevc_720p_open_gop";
    let ts = split_heads(&std::fs::read(corpus_file(name)).unwrap(), VIDEO_PID);
    let map = picture_map(&ts, VIDEO_PID);
    // Un multiple de 16 paquets perdus ne se voit pas au compteur de continuité.
    let seen = |p: &&SourcePicture| !gone(p, true).len().is_multiple_of(16);
    let cras: Vec<_> = map
        .iter()
        .skip(1)
        .filter(|p| p.kind == 'I')
        .filter(seen)
        .collect();
    let first_p = map.iter().filter(|p| p.kind == 'P').find(seen).unwrap();
    assert!(first_p.decode < cras[0].decode && cras.len() >= 2);
    let mut prefs = vec![ModePref::SoftwareOnly];
    if require_vaapi() {
        prefs.push(ModePref::Auto);
    }
    // Juste après le premier point d'accès ; puis plus loin, une P perdue dans le premier GOP.
    for (cra, before) in [(cras[0], None), (cras[1], Some(first_p))] {
        let mut cut = gone(cra, true);
        cut.extend(before.iter().flat_map(|p| gone(p, true)));
        cut.sort_unstable();
        let (_dir, src) = source_of(&drop_packets(&ts, &cut));
        let lost: Vec<u32> = (0..src.len())
            .filter(|&d| src.entry(d).unwrap().start_lost)
            .collect();
        let expected: Vec<u32> = before
            .iter()
            .map(|p| p.decode)
            .chain([cra.decode])
            .collect();
        assert_eq!(lost, expected);
        let heads: Vec<_> = map
            .iter()
            .filter(|p| p.decode > cra.decode && p.pres < cra.pres)
            .collect();
        assert_ne!(heads.len(), 0);
        for &pref in &prefs {
            let mut nav = navigator(src.clone(), pref);
            let m = manifest(name);
            for head in &heads {
                let what = format!("CRA {}, image {}, {pref:?}", cra.decode, head.decode);
                let au = src.au_info(head.decode).unwrap().unwrap();
                assert_eq!(
                    au.depends_on,
                    Some(DependsOn::Picture(cra.decode)),
                    "{what}"
                );
                match nav.frame(head.pres, band(m.dims()), None, &never) {
                    Ok(f) => assert_eq!(f.pres_idx, head.pres, "{what}"),
                    Err(FrameError::Decoder(e)) => {
                        assert_eq!(e.kind, DecodeErrorKind::InvalidData, "{what}");
                    }
                    Err(e) => panic!("{what} : {e:?}"),
                }
            }
        }
    }
}
