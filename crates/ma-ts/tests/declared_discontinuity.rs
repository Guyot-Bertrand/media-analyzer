//! Discontinuités déclarées hors bande (SEG.DISC.01, SEG.DISC.02, SEG.MISSING.01 ; complète
//! DATA.ALIGN.01) : `ts_two_videos` coupé en deux à une PUSI de 0x100 et recollé, la 2e moitié
//! avec une base de PTS décalée **en avant**, des PCR décalés d'autant et des compteurs de
//! continuité qui ne suivent pas ; l'offset de la jonction est déclaré par
//! `IndexOptions::discontinuities`, ou par la source après une lecture en échec.

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod common;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use common::{
    PMT_PID, bump_cc, index_bytes, mpeg2_intra, pid_of, pusi_offset, shift_pcr, shift_pes_pts,
    two_videos_streams,
};
use ma_core::{AlignStatus, Alignment, Discontinuities, Pcr, VecSink};
use ma_io::testing::MemSource;
use ma_io::{IoError, Locality, NetErrorKind, ReadAt, Source, SourceImpl};
use ma_store::{MessageFilter, PageFrom, Store, StoreOptions, Workspace};
use ma_testkit::corpus_file;
use ma_ts::testutil::{AfSpec, packet, pat, pes_bytes, pes_packets, pmt, psi_packets};
use ma_ts::{IndexOptions, PacketFormat, TsFile, TsIndex};

const VIDEO: u16 = 0x100;
const TWO: u16 = 0x110;
const AUDIO: u16 = 0x101;
/// Audio de la 2e moitié après un changement de PID (SEG.DISC.02).
const NEW_AUDIO: u16 = 0x121;
/// Décalage en avant de la base de temps de la 2e moitié : 20 s.
const SHIFT: u64 = 20 * 90_000;
const PTS_DISCONTINUITY: &str = "ts-pts-discontinuity";
/// `MAX_EPOCHS_PER_PROGRAM` de l'index (4 096).
const MAX_EPOCHS: usize = 4096;
/// Taille des lectures de `read_failure_resumes_as_declared`.
const CHUNK: usize = 1 << 20;

// ------------------------------------------------------------------ outils

fn opts(at: &[u64]) -> IndexOptions {
    IndexOptions {
        discontinuities: Discontinuities::new(at.to_vec()),
        ..IndexOptions::default()
    }
}

/// `ts_two_videos` avant la rupture de PTS de 0x110 (5 s), coupé à la 50e PUSI de 0x100 (2 s,
/// une IDR) : (1re moitié, 2e moitié).
fn halves() -> (Vec<u8>, Vec<u8>) {
    let data = std::fs::read(corpus_file("ts_two_videos")).unwrap();
    let cut = pusi_offset(&data, VIDEO, 50) as usize;
    let end = pusi_offset(&data, VIDEO, 125) as usize;
    (data[..cut].to_vec(), data[cut..end].to_vec())
}

/// 2e moitié décalée en avant : PTS des trois flux et PCR + `SHIFT`, compteurs + 7.
fn forward(mut second: Vec<u8>) -> Vec<u8> {
    for pid in [VIDEO, TWO, AUDIO] {
        shift_pes_pts(&mut second, pid, SHIFT);
    }
    shift_pcr(&mut second, SHIFT);
    bump_cc(&mut second, 7);
    second
}

/// Les deux moitiés recollées, la 2e décalée : (flux, offset de la jonction).
fn joined() -> (Vec<u8>, u64) {
    let (first, second) = halves();
    let cut = first.len() as u64;
    ([first, forward(second)].concat(), cut)
}

fn published(idx: &TsIndex, video: u16) -> u32 {
    idx.with_video(video, ma_ts::VideoIndex::published).unwrap()
}

/// Paquet de début de l'image de rang de présentation `pres`.
fn frame_offset(idx: &TsIndex, video: u16, pres: u32) -> u64 {
    let d = idx
        .with_video(video, |v| v.decode_idx_of(pres))
        .flatten()
        .unwrap();
    idx.au(video, d).unwrap().unwrap().start.packet_offset
}

fn pts_discontinuities(sink: &VecSink) -> usize {
    sink.messages
        .iter()
        .filter(|m| m.id == PTS_DISCONTINUITY)
        .count()
}

/// Aucune image de `video` ne rend une unité de l'autre côté de la jonction `cut` ; chaque piste
/// est `Complete` ou `NearDiscontinuity`. Rend le nombre d'images `Complete` avec des unités de
/// chaque côté (avant, après) : aucune réussite à vide.
fn assert_own_side(idx: &TsIndex, video: u16, cut: u64) -> (usize, usize) {
    let (mut before, mut after) = (0, 0);
    for pres in 0..published(idx, video) {
        let al = idx.aligned(video, pres).unwrap();
        let o = frame_offset(idx, video, pres);
        let mut complete = false;
        for tr in &al.tracks {
            assert!(
                matches!(
                    tr.status,
                    AlignStatus::Complete | AlignStatus::NearDiscontinuity { .. }
                ),
                "{video:#x} image {pres} {:#x} : {:?}",
                tr.pid,
                tr.status
            );
            for u in &tr.units {
                assert_eq!(
                    u.offset >= cut,
                    o >= cut,
                    "{video:#x} image {pres} (paquet {o}) : unité de l'autre côté {u:?}"
                );
            }
            complete |= tr.status == AlignStatus::Complete && !tr.units.is_empty();
        }
        if complete {
            if o >= cut {
                after += 1;
            } else {
                before += 1;
            }
        }
    }
    (before, after)
}

fn track_pids(al: &Alignment) -> Vec<u16> {
    al.tracks
        .iter()
        .map(|t| u16::try_from(t.pid).unwrap())
        .collect()
}

/// Premier paquet de `data` à partir de l'octet `from` qui porte un PCR.
fn first_pcr(data: &[u8], from: usize) -> usize {
    from + data[from..]
        .chunks(188)
        .position(|p| p[3] & 0x20 != 0 && p[4] >= 7 && p[5] & 0x10 != 0)
        .unwrap()
        * 188
}

// ------------------------------------------------------------------ SEG.DISC.01

#[ma_trace::covers("SEG.DISC.01", "DATA.ALIGN.01")]
#[test]
fn declared_offset_starts_new_pts_segment() {
    let (data, cut) = joined();
    // Témoin : sans déclaration, le saut en avant n'ouvre aucun segment de PTS.
    let (plain, _) = index_bytes(data.clone(), &IndexOptions::default());
    assert_eq!(plain.segments(VIDEO).len(), 1);
    let (idx, sink) = index_bytes(data, &opts(&[cut]));
    let segs = idx.segments(VIDEO);
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert!(segs[1].start_offset >= cut, "{segs:?}");
    assert_eq!(pts_discontinuities(&sink), 0, "{:?}", sink.messages);
}

#[ma_trace::covers("SEG.DISC.01", "DATA.ALIGN.01")]
#[test]
fn declared_offset_splits_every_video() {
    let (data, cut) = joined();
    let (idx, sink) = index_bytes(data, &opts(&[cut]));
    let epochs = idx.epochs(1);
    assert_eq!(epochs.len(), 2, "{epochs:?}");
    assert_eq!(epochs[1].first_offset, cut, "{epochs:?}");
    assert_eq!(epochs[0].end_offset, Some(cut));
    assert!(epochs[0].last_pcr_offset.is_some_and(|o| o < cut));
    for v in [VIDEO, TWO] {
        assert_eq!(idx.segments(v).len(), 2, "{v:#x}");
    }
    let audio = idx.store().track_segments(u32::from(AUDIO)).unwrap();
    assert_eq!(audio.len(), 2, "{audio:?}");
    assert!(audio[1].first_offset >= cut, "{audio:?}");
    assert_eq!(pts_discontinuities(&sink), 0);
    for v in [VIDEO, TWO] {
        let (before, after) = assert_own_side(&idx, v, cut);
        assert!(before > 10 && after > 10, "{v:#x} : {before} {after}");
    }
}

#[ma_trace::covers("SEG.DISC.01", "DATA.ALIGN.01")]
#[test]
fn declared_offset_forward_jump_places_early_audio() {
    let (first, second) = halves();
    let cut = first.len();
    let mut second = forward(second);
    // Paquets audio des 2 100 premiers paquets de la 2e moitié (deux PES entiers, l'audio est
    // multiplexé par rafales) placés avant son 1er PCR.
    let pcr = first_pcr(&second, 0);
    let (early, rest): (Vec<_>, Vec<_>) = second
        .chunks(188)
        .enumerate()
        .partition(|(i, p)| *i < 2100 && i * 188 > pcr && pid_of(p) == AUDIO);
    assert!(early.len() > 5, "{}", early.len());
    second = early
        .iter()
        .chain(&rest)
        .flat_map(|(_, p)| p.iter().copied())
        .collect();
    let pcr = cut + first_pcr(&second, 0);
    let data = [first, second].concat();
    let cut = cut as u64;
    let early_units = |idx: &TsIndex| -> Vec<ma_core::Unit> {
        idx.store()
            .units(u32::from(AUDIO), 0..u64::MAX)
            .unwrap()
            .into_iter()
            .filter(|u| u.offset >= cut && u.offset < pcr as u64 && u.pts33.is_some())
            .collect()
    };
    // Témoin : époque ouverte au PCR suivant seulement (sans déclaration), ces unités restent
    // dans le segment d'avant la jonction.
    let (plain, _) = index_bytes(data.clone(), &IndexOptions::default());
    let units = early_units(&plain);
    assert!(units.len() > 3, "{units:?}");
    assert!(units.iter().all(|u| u.seg == Some(0)), "{units:?}");

    let (idx, _) = index_bytes(data, &opts(&[cut]));
    let segs = idx.store().track_segments(u32::from(AUDIO)).unwrap();
    assert_eq!(segs.len(), 2, "{segs:?}");
    let units = early_units(&idx);
    assert!(units.len() > 3, "{units:?}");
    assert!(
        units.iter().all(|u| u.seg == Some(segs[1].seg)),
        "{units:?}"
    );
    // Rendues avec les images d'après la jonction (celles qui ne précèdent pas leur 1re image :
    // l'audio est multiplexé en avance sur la vidéo).
    let mut shown = BTreeSet::new();
    let mut first_pts = u64::MAX;
    for pres in 0..published(&idx, VIDEO) {
        if frame_offset(&idx, VIDEO, pres) < cut {
            continue;
        }
        let d = idx
            .with_video(VIDEO, |v| v.decode_idx_of(pres))
            .flatten()
            .unwrap();
        let raw = idx.au(VIDEO, d).unwrap().unwrap().pts_raw as u64 & common::MASK_33;
        first_pts = first_pts.min(raw);
        let al = idx.aligned(VIDEO, pres).unwrap();
        for tr in al.tracks.iter().filter(|t| t.pid == u32::from(AUDIO)) {
            shown.extend(tr.units.iter().map(|u| u.seq));
        }
    }
    let covered: Vec<_> = units
        .iter()
        .filter(|u| u.pts33.unwrap() >= first_pts)
        .collect();
    assert!(covered.len() > 3, "{first_pts} {units:?}");
    for u in covered {
        assert!(shown.contains(&u.seq), "unité non rendue {u:?}");
    }
    assert_own_side(&idx, VIDEO, cut);
}

#[ma_trace::covers("SEG.DISC.01", "DATA.ALIGN.01")]
#[test]
fn declared_and_inband_discontinuity_one_epoch() {
    let (mut data, cut) = joined();
    // `discontinuity_indicator` sur le 1er PCR de la 2e moitié.
    let pcr = first_pcr(&data, cut as usize);
    data[pcr + 5] |= 0x80;
    let (inband, _) = index_bytes(data.clone(), &IndexOptions::default());
    assert_eq!(inband.epochs(1).len(), 2);
    let (idx, sink) = index_bytes(data, &opts(&[cut]));
    let epochs = idx.epochs(1);
    assert_eq!(epochs.len(), 2, "{epochs:?}");
    assert_eq!(epochs[1].first_offset, cut);
    for v in [VIDEO, TWO] {
        assert_eq!(idx.segments(v).len(), 2, "{v:#x}");
    }
    assert_eq!(
        idx.store().track_segments(u32::from(AUDIO)).unwrap().len(),
        2
    );
    assert_eq!(pts_discontinuities(&sink), 0, "{:?}", sink.messages);
}

#[ma_trace::covers("SEG.DISC.01", "DATA.ALIGN.01")]
#[test]
fn declared_offset_mid_packet_applies_next_packet() {
    let (data, cut) = joined();
    let (idx, sink) = index_bytes(data, &opts(&[cut - 100]));
    let epochs = idx.epochs(1);
    assert_eq!(epochs.len(), 2, "{epochs:?}");
    assert_eq!(epochs[1].first_offset, cut, "{epochs:?}");
    assert_eq!(idx.segments(VIDEO).len(), 2);
    assert_eq!(pts_discontinuities(&sink), 0);
}

// ------------------------------------------------------------------ SEG.DISC.02

/// Programme 1 de `data` déclaré par une PMT de version `version` qui déclare `streams`, une
/// PMT de plus en tête.
fn with_pmt(data: &[u8], version: u8, streams: &[u16]) -> Vec<u8> {
    let section = pmt(1, version, VIDEO, &[], &two_videos_streams(streams));
    let mut out = psi_packets(PMT_PID, &section, 0)[0].to_vec();
    for p in data.chunks(188) {
        if pid_of(p) == PMT_PID {
            out.extend(psi_packets(PMT_PID, &section, p[3] & 0x0F)[0]);
        } else {
            out.extend_from_slice(p);
        }
    }
    out
}

/// Remplace le PID `from` par `to` dans chaque paquet.
fn repid(data: &mut [u8], from: u16, to: u16) {
    for p in data.chunks_mut(188) {
        if pid_of(p) == from {
            p[1] = (p[1] & 0xE0) | (to >> 8) as u8;
            p[2] = to as u8;
        }
    }
}

#[ma_trace::covers("SEG.DISC.02", "DATA.ALIGN.01")]
#[test]
fn declared_offset_with_pid_change_keeps_alignment() {
    let (first, second) = halves();
    let first = with_pmt(&first, 0, &[VIDEO, TWO, AUDIO]);
    let cut = first.len() as u64;
    // 2e moitié : nouvelle PMT (plus de 0x110, audio sous 0x121) dès la jonction.
    let mut second = forward(second);
    repid(&mut second, AUDIO, NEW_AUDIO);
    repid(&mut second, TWO, 0x1FFF);
    let second = with_pmt(&second, 1, &[VIDEO, NEW_AUDIO]);
    let (idx, sink) = index_bytes([first, second].concat(), &opts(&[cut]));
    assert_eq!(pts_discontinuities(&sink), 0);
    assert_eq!(idx.program_of_video(TWO), None);
    let o = frame_offset(&idx, TWO, 0);
    assert!(o < cut);
    assert_eq!(idx.program_of_video_at(TWO, o), Some(1));
    // Images de 0x110 (toutes d'avant la jonction) : alignement gardé avec l'audio 0x101.
    let mut with_audio = 0;
    for pres in 0..published(&idx, TWO) {
        let al = idx.aligned(TWO, pres).unwrap();
        let audio = al
            .tracks
            .iter()
            .find(|t| t.pid == u32::from(AUDIO))
            .unwrap();
        assert_eq!(audio.status, AlignStatus::Complete, "image {pres}");
        with_audio += usize::from(!audio.units.is_empty());
        for t in al.tracks.iter().filter(|t| t.pid == u32::from(NEW_AUDIO)) {
            assert!(t.units.is_empty(), "image {pres} : {:?}", t.units);
        }
    }
    assert!(with_audio > 10, "{with_audio}");
    // Images de 0x100 d'après la jonction : le nouveau programme, 0x121 seulement.
    let mut after = 0;
    for pres in 0..published(&idx, VIDEO) {
        if frame_offset(&idx, VIDEO, pres) < cut {
            continue;
        }
        let al = idx.aligned(VIDEO, pres).unwrap();
        assert_eq!(track_pids(&al), vec![NEW_AUDIO], "image {pres}");
        let t = &al.tracks[0];
        if t.status == AlignStatus::Complete && !t.units.is_empty() {
            after += 1;
        }
    }
    assert!(after > 50, "{after}");
    assert_own_side(&idx, VIDEO, cut);
}

/// Publicité sous d'autres PID entre deux parties du programme (`EXT-X-DISCONTINUITY` aux deux
/// jonctions) : le retour des PID du programme n'est pas un défaut. Non déclaré, il le reste.
#[ma_trace::covers("SEG.DISC.01", "SEG.DISC.02")]
#[test]
fn video_pid_back_at_a_declared_junction_is_quiet() {
    let (first, second) = halves();
    let a = with_pmt(&first, 0, &[VIDEO, AUDIO]);
    let mut ad = forward(second.clone());
    repid(&mut ad, VIDEO, 0x1FFF);
    let ad = with_pmt(&ad, 1, &[TWO, AUDIO]);
    let back = with_pmt(&forward(forward(second)), 2, &[VIDEO, AUDIO]);
    let cuts = [a.len() as u64, (a.len() + ad.len()) as u64];
    let data = [a, ad, back].concat();
    let (idx, sink) = index_bytes(data.clone(), &opts(&cuts));
    assert_eq!(idx.segments(VIDEO).len(), 2);
    assert_eq!(pts_discontinuities(&sink), 0, "{:?}", sink.messages);
    let (_, sink) = index_bytes(data, &IndexOptions::default());
    assert!(pts_discontinuities(&sink) >= 1);
}

// ------------------------------------------------------------------ SEG.MISSING.01

/// Source HTTP de test : la plage `lost` est un segment perdu (toute lecture qui l'atteint
/// échoue) ; la reprise rend sa fin et la déclare. `later` : segment sain qui ne se lit plus.
#[derive(Debug)]
struct Lossy {
    inner: MemSource,
    lost: std::ops::Range<u64>,
    disc: Arc<Discontinuities>,
    later: Mutex<std::ops::Range<u64>>,
    kind: Mutex<NetErrorKind>,
}

impl Lossy {
    fn new(data: Vec<u8>, lost: std::ops::Range<u64>, disc: Arc<Discontinuities>) -> Arc<Lossy> {
        Arc::new(Lossy {
            inner: MemSource::new(data),
            lost,
            disc,
            later: Mutex::new(0..0),
            kind: Mutex::new(NetErrorKind::Status(404)),
        })
    }

    fn later(&self) -> std::ops::Range<u64> {
        self.later.lock().unwrap().clone()
    }
}

impl ReadAt for Lossy {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let end = offset + buf.len() as u64;
        let hit = |r: &std::ops::Range<u64>| offset < r.end && end > r.start;
        if hit(&self.lost) || hit(&self.later()) {
            return Err(IoError::Net {
                kind: self.kind.lock().unwrap().clone(),
                url: "http://127.0.0.1/s1.ts".into(),
            });
        }
        self.inner.read_at(offset, buf)
    }
}

impl SourceImpl for Lossy {
    fn check_unchanged(&self) -> Result<(), IoError> {
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Remote
    }

    fn resume_after(&self, failed_offset: u64) -> Option<u64> {
        (failed_offset < self.lost.end).then(|| {
            self.disc.push(self.lost.clone());
            self.lost.end
        })
    }

    fn failed_segment_start(&self, offset: u64) -> Option<u64> {
        [self.later(), self.lost.clone()]
            .into_iter()
            .filter(|r| offset < r.end)
            .map(|r| r.start)
            .min()
    }
}

#[ma_trace::covers("SEG.MISSING.01", "SEG.DISC.01")]
#[test]
fn read_failure_resumes_as_declared() {
    let (first, second) = halves();
    let second = forward(second);
    // Images des deux moitiés recollées sans perte, la jonction déclarée.
    let (whole, _) = index_bytes(
        [first.clone(), second.clone()].concat(),
        &opts(&[first.len() as u64]),
    );
    // Et, par vidéo, la case du segment perdu : ses images, en nombre inconnu.
    let want = (published(&whole, VIDEO) + 1, published(&whole, TWO) + 1);
    // Un segment perdu de 100 paquets entre les deux. Lectures de 1 Mio : celle qui atteint le
    // segment perdu commence dans la 1re moitié (plus de 1 Mio), dont la fin est quand même
    // indexée (lecture à cheval, Tâche 7) ; puis l'index reprend après le segment perdu.
    assert!(
        first.len() > CHUNK && first.len() % CHUNK != 0,
        "{}",
        first.len()
    );
    let (f, store, lost, disc) = index_lossy(first, second);
    let idx = f.index();
    assert!(idx.progress().complete);
    assert_eq!(disc.to_vec(), vec![lost.end]);
    assert_eq!((published(idx, VIDEO), published(idx, TWO)), want);
    let epochs = idx.epochs(1);
    assert_eq!(epochs.len(), 2, "{epochs:?}");
    assert_eq!(epochs[1].first_offset, lost.end);
    assert_eq!(idx.segments(VIDEO).len(), 2);
    let filter = MessageFilter {
        ids: vec![PTS_DISCONTINUITY.to_owned(), "ts-cc-gap".to_owned()],
        ..MessageFilter::default()
    };
    let got = store.messages(&filter, PageFrom::Start, 10).unwrap();
    assert!(got.is_empty(), "{got:?}");
}

/// Indexation jusqu'au bout de `first`, d'un segment perdu de 100 paquets, puis de `second` :
/// (fichier, base, plage perdue, discontinuités).
fn index_lossy(
    first: Vec<u8>,
    second: Vec<u8>,
) -> (
    TsFile,
    Arc<Store>,
    std::ops::Range<u64>,
    Arc<Discontinuities>,
) {
    let (f, store, src) = index_lossy_source(first, second);
    (f, store, src.lost.clone(), Arc::clone(&src.disc))
}

/// [`index_lossy`], avec la source.
fn index_lossy_source(first: Vec<u8>, second: Vec<u8>) -> (TsFile, Arc<Store>, Arc<Lossy>) {
    let start = first.len() as u64;
    let lost = start..start + 100 * 188;
    let data = [first, vec![0u8; 100 * 188], second].concat();
    let disc = Discontinuities::empty();
    let lossy = Lossy::new(data, lost.clone(), Arc::clone(&disc));
    let src = Source::Http(Arc::clone(&lossy) as Arc<dyn SourceImpl>);
    let ws = Arc::new(Workspace::temporary().unwrap());
    let store = ws.create_store(StoreOptions::default()).unwrap();
    let mut f = TsFile::start_with_options(
        src,
        PacketFormat::Ts188,
        0,
        Arc::clone(&store),
        Vec::new(),
        IndexOptions {
            chunk_size: CHUNK,
            discontinuities: Arc::clone(&disc),
            ..IndexOptions::default()
        },
    );
    f.join().unwrap();
    (f, store, lossy)
}

/// Octets, instant et marque `damaged` de chaque image de `pid`, ordre de décodage.
fn images(f: &TsFile, pid: u16) -> Vec<(Vec<u8>, i64, bool)> {
    let src = f.source(pid).unwrap();
    (0..published(f.index(), pid))
        .map(|i| {
            let au = src.au_info(i).unwrap().unwrap();
            let mut buf = Vec::new();
            src.read_au_at(&au, &mut buf).unwrap();
            (buf, au.pts_raw, au.damaged)
        })
        .collect()
}

/// `data` indexé jusqu'au bout, jonctions saines déclarées en `at`.
fn file(data: Vec<u8>, at: &[u64]) -> TsFile {
    file_across(data, Discontinuities::new(at.to_vec()))
}

fn file_across(data: Vec<u8>, discontinuities: Arc<Discontinuities>) -> TsFile {
    let src = Source::Http(Lossy::new(data, 0..0, Discontinuities::empty()));
    let store = Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap();
    let mut f = TsFile::start_with_options(
        src,
        PacketFormat::Ts188,
        0,
        store,
        Vec::new(),
        IndexOptions {
            discontinuities,
            ..IndexOptions::default()
        },
    );
    f.join().unwrap();
    f
}

/// Octets de synchro abîmés dans les derniers paquets avant un segment perdu : l'indexation
/// reprend quand même après lui, et n'annonce pas la suite de la ressource comme sautée.
#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn bad_sync_just_before_a_lost_segment_does_not_stop() {
    let (first, second) = halves();
    let second = forward(second);
    let (f, ..) = index_lossy(first.clone(), second.clone());
    let want = published(f.index(), VIDEO);
    for back in 1..=5 {
        let mut first = first.clone();
        let at = first.len() - back * 188;
        first[at] = 0;
        let (f, store, lost, _) = index_lossy(first, second.clone());
        let idx = f.index();
        assert!(idx.progress().complete, "{back}");
        assert!(published(idx, VIDEO) + 1 >= want, "{back}");
        assert_eq!(idx.segments(VIDEO).len(), 2, "{back}");
        let filter = MessageFilter {
            ids: vec!["ts-resync".to_owned()],
            ..MessageFilter::default()
        };
        let got = store.messages(&filter, PageFrom::Start, 10).unwrap();
        assert_eq!(got.len(), 1, "{back} : {got:?}");
        assert_eq!(got[0].offset, Some(at as u64));
        let skipped = got[0].params.iter().find(|p| p.0 == "skipped").unwrap();
        let ma_core::Param::UInt(n) = skipped.1 else {
            panic!("{skipped:?}")
        };
        assert!(at as u64 + n <= lost.start, "{back} : {n} octets sautés");
    }
}

// ------------------------------------------------------------------ PES à la jonction

/// Quel que soit le compteur du 1er paquet d'après une jonction déclarée (égal au dernier
/// compris : ce n'est pas un doublon), aucune image n'est perdue, altérée ni marquée.
#[ma_trace::covers("SEG.DISC.01")]
#[test]
fn any_counter_after_a_declared_junction_keeps_every_image() {
    let (first, second) = halves();
    let cut = first.len() as u64;
    let plain = file([first.clone(), second.clone()].concat(), &[]);
    let audio = |f: &TsFile| {
        let units = f.index().store().units(u32::from(AUDIO), 0..u64::MAX);
        let units = units.unwrap();
        units.iter().map(|u| (u.offset, u.size)).collect::<Vec<_>>()
    };
    let want = (images(&plain, VIDEO), images(&plain, TWO));
    for n in 0..16 {
        let mut second = second.clone();
        bump_cc(&mut second, n);
        let f = file([first.clone(), second].concat(), &[cut]);
        assert!((images(&f, VIDEO), images(&f, TWO)) == want, "décalage {n}");
        assert_eq!(audio(&f), audio(&plain), "décalage {n}");
    }
}

/// 2e moitié qui commence au milieu d'un PES vidéo : ses 1ers octets ne sont pas collés à l'image
/// d'avant la jonction. Un segment perdu laisse un trou, qui marque cette image ; une jonction
/// déclarée saine, non. La relecture rend les mêmes octets que l'indexation.
#[ma_trace::covers("SEG.DISC.01", "SEG.MISSING.01")]
#[test]
fn pes_never_continues_across_a_junction() {
    let (first, second) = halves();
    let cut = first.len();
    let plain = images(&file([first.clone(), second.clone()].concat(), &[]), VIDEO);
    let n = published(file(first.clone(), &[]).index(), VIDEO) as usize;
    // Sans le 1er paquet vidéo (PUSI) : la suite de son PES ouvre la 2e moitié, à tous les
    // compteurs (égal au dernier de la 1re, qui le suit, autre).
    for bump in 0..16 {
        let mut second = second[188..].to_vec();
        bump_cc(&mut second, bump);
        let joined = [first.clone(), second.clone()].concat();
        for lost in [false, true] {
            let disc = if lost {
                Discontinuities::with_lost(Vec::new(), &[cut as u64])
            } else {
                Discontinuities::new(vec![cut as u64])
            };
            let mut got = images(&file_across(joined.clone(), disc), VIDEO);
            if lost {
                // La case du segment perdu.
                let case = got.remove(n);
                assert!(case.0.is_empty() && case.2, "{bump}");
            }
            // L'image privée de son en-tête est la seule qui manque.
            assert_eq!(got.len(), plain.len() - 1, "{bump} {lost}");
            assert!(got[..n - 1] == plain[..n - 1], "{bump} {lost}");
            assert!(got[n..] == plain[n + 1..], "{bump} {lost}");
            let (last, want) = (&got[n - 1], &plain[n - 1]);
            assert!(last.0 == want.0, "{bump} {lost} : {}", last.0.len());
            assert_eq!(last.2, lost, "{bump}");
        }
        // Segment perdu en cours de lecture : même marque.
        let (f, ..) = index_lossy(first.clone(), second);
        let src = f.source(VIDEO).unwrap();
        assert_eq!(published(f.index(), VIDEO) as usize, plain.len());
        for i in 0..plain.len() {
            let au = src.au_info(i as u32).unwrap().unwrap();
            assert_eq!(au.damaged, i == n - 1 || i == n, "{bump} {i}");
        }
    }
}

/// Autour d'un segment perdu en cours de lecture, chaque image se relit : par le cache de la
/// navigation et, avec sa carte, par la lecture directe du contrôle de syntaxe. La perte qui
/// abîme la dernière image d'avant est le 1er paquet vidéo d'après, même loin du PES suivant.
#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn every_image_around_a_lost_segment_is_read_again() {
    let (first, second) = halves();
    let plain = images(&file([first.clone(), second.clone()].concat(), &[]), VIDEO);
    let n = published(file(first.clone(), &[]).index(), VIDEO) as usize;
    // Suite d'un PES vidéo de 1 ou 20 paquets, dont le début est perdu, puis la 2e moitié.
    for rest in [1u8, 20] {
        let mut tail: Vec<u8> = (0..rest)
            .flat_map(|cc| {
                let mut p = vec![0x77u8; 188];
                p[..4].copy_from_slice(&[0x47, 0x01, 0x00, 0x10 | (cc & 0x0F)]);
                p
            })
            .collect();
        let mut second = second.clone();
        let bump = rest.wrapping_sub(second[3]) & 0x0F;
        bump_cc(&mut second, bump);
        tail.extend(second);
        let (f, _store, lost, _) = index_lossy(first.clone(), tail);
        let mut got = images(&f, VIDEO);
        // La case du segment perdu est entre les deux moitiés.
        let case = got.remove(n);
        assert!(case.0.is_empty() && case.2, "{rest}");
        assert!(got.iter().map(|i| &i.0).eq(plain.iter().map(|i| &i.0)));
        let (src, reader) = (f.source(VIDEO).unwrap(), f.reader());
        let mut map = ma_ts::EsMap::default();
        let mut buf = Vec::new();
        for (i, want) in plain.iter().enumerate() {
            let au = src.au_info((i + usize::from(i >= n)) as u32);
            let au = au.unwrap().unwrap();
            f.index()
                .read_entry(&*reader, VIDEO, &au, &mut buf, &mut map)
                .unwrap_or_else(|e| panic!("{rest} image {i} : {e:?}"));
            assert!(buf == want.0, "{rest} image {i}");
            assert_eq!(au.damaged, i == n - 1, "{rest} image {i}");
            // Les octets sautés n'ont pas de numéro : le paquet qui suit la perte a celui du
            // 1er créneau perdu.
            let packet = (i == n - 1).then_some(lost.start / 188);
            assert_eq!(map.loss_packet(), packet, "{rest} image {i}");
        }
    }
}

/// Image à cheval sur un segment perdu : seul ce segment est sauté à la relecture. Un segment sain
/// qui ne se lit plus, ou une lecture annulée, est une erreur, jamais une image amputée.
#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn only_the_lost_segment_is_skipped_when_read_again() {
    let (first, second) = halves();
    let n = published(file(first.clone(), &[]).index(), VIDEO);
    // PES entier après la perte, sans code de début : la suite de l'image d'avant.
    let mut p = vec![0x77u8; 188];
    p[..4].copy_from_slice(&[0x47, 0x41, 0x00, 0x10]);
    p[4..13].copy_from_slice(&[0, 0, 1, 0xE0, 0, 0, 0x80, 0, 0]);
    let (f, _store, lossy) = index_lossy_source(first, [p, second].concat());
    let (src, reader) = (f.source(VIDEO).unwrap(), f.reader());
    let au = src.au_info(n - 1).unwrap().unwrap();
    assert!(
        au.start.packet_offset < lossy.lost.start && au.end.packet_offset >= lossy.lost.end,
        "{au:?}"
    );
    let read = || {
        let (mut buf, mut map) = (Vec::new(), ma_ts::EsMap::default());
        f.index()
            .read_entry(&*reader, VIDEO, &au, &mut buf, &mut map)
            .map(|()| buf)
    };
    let whole = read().unwrap();
    assert!(whole.windows(175).any(|w| w == [0x77; 175]));
    // Le segment sain d'avant la perte ne se lit plus.
    *lossy.later.lock().unwrap() = au.start.packet_offset..lossy.lost.start;
    assert!(matches!(read(), Err(IoError::Net { .. })), "segment sain");
    *lossy.later.lock().unwrap() = 0..0;
    assert_eq!(read().unwrap(), whole);
    *lossy.kind.lock().unwrap() = NetErrorKind::Cancelled;
    assert!(
        matches!(
            read(),
            Err(IoError::Net {
                kind: NetErrorKind::Cancelled,
                ..
            })
        ),
        "annulation"
    );
}

/// En-tête PES à cheval sur un segment perdu : c'est la perte qui le coupe, pas un défaut du
/// segment suivant. À une jonction déclarée saine, l'en-tête inachevé est un vrai défaut.
#[ma_trace::covers("SEG.MISSING.01", "SEG.DISC.01")]
#[test]
fn pes_header_cut_by_a_lost_segment_is_not_invalid() {
    let (mut first, second) = halves();
    let cc = first
        .chunks(188)
        .rfind(|p| pid_of(p) == VIDEO)
        .map_or(0, |p| (p[3] + 1) & 0x0F);
    // PUSI dont la charge utile (4 octets) ne contient pas tout l'en-tête PES.
    let mut p = vec![0xFFu8; 188];
    p[..6].copy_from_slice(&[0x47, 0x41, 0x00, 0x30 | cc, 179, 0]);
    p[184..].copy_from_slice(&[0, 0, 1, 0xE0]);
    first.extend(p);
    let cut = first.len() as u64;
    let data = [first, second].concat();
    for lost in [true, false] {
        let discontinuities = if lost {
            Discontinuities::with_lost(Vec::new(), &[cut])
        } else {
            Discontinuities::new(vec![cut])
        };
        let options = IndexOptions {
            discontinuities,
            ..IndexOptions::default()
        };
        let (_, sink) = index_bytes(data.clone(), &options);
        let n = sink
            .messages
            .iter()
            .filter(|m| m.id == "ts-pes-invalid")
            .count();
        assert_eq!(n, usize::from(!lost));
    }
}

/// Clips mis bout à bout qui portent chacun un seul paquet de données, au compteur 0 : chacun
/// rend son unité (SEG.EVENT.01 : un événement par clip).
#[ma_trace::covers("SEG.DISC.01", "SEG.EVENT.01")]
#[test]
fn one_packet_pes_per_clip_is_never_a_duplicate() {
    let (mut data, starts) = pieces(3);
    for p in data.chunks_mut(188).filter(|p| pid_of(p) == 0x102) {
        p[3] &= 0xF0;
    }
    let (idx, _) = index_bytes(data, &opts(&starts[1..]));
    let units = idx.store().units(0x102, 0..u64::MAX).unwrap();
    assert_eq!(units.len(), 3, "{units:?}");
}

// ------------------------------------------------------------------ plafond des époques

/// Morceaux répétés de deux images MPEG-2 intra (0x100) et d'un PES de données (0x102), chacun
/// à sa base de temps (10 s plus loin que le précédent) : (flux, début de chaque morceau).
fn pieces(n: u64) -> (Vec<u8>, Vec<u64>) {
    const DATA: u16 = 0x102;
    let mut packets: Vec<[u8; 188]> = Vec::new();
    packets.extend(psi_packets(0, &pat(1, 0, &[(1, PMT_PID)]), 0));
    packets.extend(psi_packets(
        PMT_PID,
        &pmt(1, 0, VIDEO, &[], &[(0x02, VIDEO, &[]), (0x06, DATA, &[])]),
        0,
    ));
    let au = mpeg2_intra(200);
    let (mut cc_v, mut cc_d) = (0u8, 0u8);
    let mut starts = Vec::new();
    for i in 0..n {
        starts.push(packets.len() as u64 * 188);
        let base = 90_000 + i * 900_000;
        for k in 0..2u64 {
            let pcr = Pcr {
                base: base + k * 3600,
                ext: 0,
            };
            let af = AfSpec {
                discontinuity: false,
                random_access: false,
                pcr: Some(pcr),
            };
            packets.push(packet(VIDEO, false, cc_v, Some(af), &[]));
            let pts = base + 9000 + k * 3600;
            let video = pes_packets(VIDEO, cc_v, &pes_bytes(Some(pts), None, &au), 184);
            cc_v = cc_v.wrapping_add(video.len() as u8) & 0x0F;
            packets.extend(video);
            if k == 0 {
                let data = pes_packets(DATA, cc_d, &pes_bytes(Some(pts), None, &[0x42; 20]), 184);
                cc_d = cc_d.wrapping_add(data.len() as u8) & 0x0F;
                packets.extend(data);
            }
        }
    }
    (packets.iter().flatten().copied().collect(), starts)
}

#[ma_trace::covers("SEG.DISC.01", "DATA.ALIGN.01")]
#[test]
fn declared_beyond_epoch_cap_never_mixes() {
    let n = MAX_EPOCHS as u64 + 40;
    let (data, starts) = pieces(n);
    let (idx, _) = index_bytes(data, &opts(&starts[1..]));
    assert_eq!(idx.epochs(1).len(), MAX_EPOCHS);
    let piece = |o: u64| starts.partition_point(|&s| s <= o) - 1;
    let total = published(&idx, VIDEO);
    assert_eq!(total, 2 * n as u32);
    // Images des morceaux au-delà du plafond (et quelques-unes avant).
    let (mut complete, mut checked) = (0, 0);
    for pres in total - 2 * 60..total {
        let al = idx.aligned(VIDEO, pres).unwrap();
        let own = piece(frame_offset(&idx, VIDEO, pres));
        for tr in &al.tracks {
            if tr.status != AlignStatus::Complete || tr.units.is_empty() {
                continue;
            }
            let from: BTreeSet<usize> = tr.units.iter().map(|u| piece(u.offset)).collect();
            assert_eq!(
                from,
                BTreeSet::from([own]),
                "image {pres} (morceau {own}) : {:?}",
                tr.units
            );
            complete += 1;
        }
        checked += 1;
    }
    assert_eq!(checked, 120);
    assert!(complete > 20, "{complete}");
}

/// Limite reconstituée suivie d'un paquet sans charge utile du PID : le trou de compteur, constaté
/// au paquet suivant, porte la marque.
#[ma_trace::covers("HLS.RECON.06")]
#[test]
fn soft_mark_waits_for_a_payload_packet() {
    let (first, mut second) = halves();
    bump_cc(&mut second, 7);
    let mut only = vec![0xFFu8; 188];
    only[..6].copy_from_slice(&[0x47, 0x01, 0x00, 0x20 | (second[3] & 0x0F), 183, 0]);
    assert_eq!((pid_of(&only), pid_of(&second)), (VIDEO, VIDEO));
    let cut = first.len() as u64;
    let options = IndexOptions {
        soft_boundaries: Arc::from([cut].as_slice()),
        ..IndexOptions::default()
    };
    let (_, sink) = index_bytes([first, only, second].concat(), &options);
    let gaps: Vec<_> = sink
        .messages
        .iter()
        .filter(|m| m.id == "ts-cc-gap" && m.pid == Some(VIDEO))
        .collect();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert_eq!(gaps[0].offset, Some(cut + 188));
    assert!(
        gaps[0].params.iter().any(|(k, _)| *k == "reconstructed"),
        "{:?}",
        gaps[0]
    );
}

/// Image qui se poursuit dans le PES d'après une jonction déclarée : la relecture franchit la
/// jonction comme l'indexation, sans les octets du PES coupé et sans prendre pour un doublon le
/// paquet qui ouvre le suivant, quel que soit son compteur.
#[ma_trace::covers("SEG.DISC.01")]
#[test]
fn reread_crosses_a_declared_junction_like_the_index() {
    let (first, second) = halves();
    let cut = first.len() as u64;
    let plain = images(&file([first.clone(), second.clone()].concat(), &[]), VIDEO);
    let n = published(file(first.clone(), &[]).index(), VIDEO) as usize;
    let ts_packet = |pusi: u8, cc: u8, head: &[u8], fill: u8| {
        let mut p = vec![fill; 188];
        p[..4].copy_from_slice(&[0x47, pusi | 0x01, 0x00, 0x10 | cc]);
        p[4..4 + head.len()].copy_from_slice(head);
        p
    };
    for cc in 0..16u8 {
        // Fin d'un PES dont le début manque, puis un PES sans horodatage qui continue l'image.
        let mut data = first.clone();
        data.extend(ts_packet(0, cc, &[], 0x77));
        data.extend(ts_packet(
            0x40,
            (cc + 1) & 0x0F,
            &[0, 0, 1, 0xE0, 0, 0, 0x80, 0, 0],
            0x55,
        ));
        // La suite prend les compteurs d'après.
        let mut second = second.clone();
        let bump = (cc + 2).wrapping_sub(second[3]) & 0x0F;
        bump_cc(&mut second, bump);
        data.extend(second);
        let f = file(data, &[cut]);
        let au = f.source(VIDEO).unwrap().au_info(n as u32 - 1).unwrap();
        assert!(au.unwrap().end.packet_offset > cut, "{cc}");
        let got = &images(&f, VIDEO)[n - 1].0;
        let mut want = plain[n - 1].0.clone();
        want.extend([0x55; 175]);
        assert!(*got == want, "{cc} : {} pour {}", got.len(), want.len());
    }
}
