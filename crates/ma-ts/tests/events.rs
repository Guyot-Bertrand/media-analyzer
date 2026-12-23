//! Événements d'un TS (SEG.EVENT.01) : PES ID3 (piste `Data` de `stream_type` 0x15 à
//! `metadata_descriptor` `ID3 `) et sections SCTE-35 relevés sur les unités de piste de M8-0,
//! puis rattachés aux images par l'alignement, jamais par comparaison de PTS bruts.

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod common;

use std::collections::BTreeMap;

use common::{PMT_PID, index_bytes, mpeg2_intra};
use ma_core::{Discontinuities, Pcr};
use ma_store::{EventKind, EventRow, EventSource, MAX_EVENT_PAYLOAD, ReadLane};
use ma_ts::testutil::{
    AfSpec, descriptor, packet, pat, pes_bytes_with_id, pes_packets, pmt, psi_packets,
};
use ma_ts::{ID3_SCHEME, IndexOptions, SCTE35_SCHEME, TsIndex};

const VIDEO: u16 = 0x100;
const ID3: u16 = 0x102;
/// Données à `stream_type` 0x15 sans `metadata_descriptor` : pas des événements.
const OTHER: u16 = 0x103;
const SCTE: u16 = 0x1F4;
/// Durée d'une image (25 i/s).
const STEP: u64 = 3600;
const P0: u64 = 900_000;
/// Images par moitié (6 s), et image des événements (au milieu : à plus de `MARGIN_TICKS` des
/// limites de segment, où l'alignement serait ambigu).
const FRAMES: u64 = 150;
const EVENT_FRAME: u64 = 75;

/// `metadata_descriptor` des métadonnées temporisées ID3 (Apple).
fn id3_descriptor() -> Vec<u8> {
    let mut d = vec![0xFF, 0xFF];
    d.extend(b"ID3 ");
    d.push(0xFF);
    d.extend(b"ID3 ");
    d.extend([0x00, 0x0F]);
    descriptor(0x26, &d)
}

fn synchsafe(n: usize) -> [u8; 4] {
    [
        (n >> 21 & 0x7F) as u8,
        (n >> 14 & 0x7F) as u8,
        (n >> 7 & 0x7F) as u8,
        (n & 0x7F) as u8,
    ]
}

/// Balise ID3v2.4 d'une trame `PRIV` de `extra` octets de plus que l'horodatage Apple.
fn id3_tag(extra: usize) -> Vec<u8> {
    let mut data = b"com.apple.streaming.transportStreamTimestamp\0".to_vec();
    data.extend([0, 0, 0, 0, 0, 0, 0, 1]);
    data.resize(data.len() + extra, 0x5A);
    let mut body = b"PRIV".to_vec();
    body.extend(synchsafe(data.len()));
    body.extend([0, 0]);
    body.extend(data);
    let mut v = b"ID3\x04\x00\x00".to_vec();
    v.extend(synchsafe(body.len()));
    v.extend(body);
    v
}

/// Section SCTE-35 courte (`splice_null`), `tag` dans son dernier octet utile.
fn scte35_section(tag: u8) -> Vec<u8> {
    vec![
        0xFC, 0x30, 0x11, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xF0, 0x00, 0x00, 0x00,
        0x00, 0x00, tag, 0x00, 0x00,
    ]
}

/// Flux TS en construction (compteurs de continuité par PID).
#[derive(Default)]
struct Ts {
    packets: Vec<[u8; 188]>,
    cc: BTreeMap<u16, u8>,
}

impl Ts {
    fn next_cc(&mut self, pid: u16, n: usize) -> u8 {
        let cc = self.cc.entry(pid).or_insert(0);
        let first = *cc;
        *cc = cc.wrapping_add(n as u8) & 0x0F;
        first
    }

    fn offset(&self) -> u64 {
        self.packets.len() as u64 * 188
    }

    fn psi(&mut self, pid: u16, section: &[u8]) -> u64 {
        let at = self.offset();
        let cc = self.next_cc(pid, 0);
        let p = psi_packets(pid, section, cc);
        self.next_cc(pid, p.len());
        self.packets.extend(p);
        at
    }

    fn tables(&mut self) {
        let id3 = id3_descriptor();
        self.psi(0, &pat(1, 0, &[(1, PMT_PID)]));
        self.psi(
            PMT_PID,
            &pmt(
                1,
                0,
                VIDEO,
                &[],
                &[
                    (0x02, VIDEO, &[]),
                    (0x15, ID3, &id3),
                    (0x15, OTHER, &[]),
                    (0x86, SCTE, &[]),
                ],
            ),
        );
    }

    /// PES complet sur `pid` ; rend l'offset de son paquet de début.
    fn pes(&mut self, pid: u16, stream_id: u8, pts: u64, es: &[u8]) -> u64 {
        let at = self.offset();
        let cc = self.next_cc(pid, 0);
        let p = pes_packets(
            pid,
            cc,
            &pes_bytes_with_id(stream_id, Some(pts), None, es, 0),
            184,
        );
        self.next_cc(pid, p.len());
        self.packets.extend(p);
        at
    }

    fn pcr(&mut self, base: u64) {
        let cc = self.next_cc(VIDEO, 0);
        let af = AfSpec {
            discontinuity: false,
            random_access: false,
            pcr: Some(Pcr { base, ext: 0 }),
        };
        self.packets.push(packet(VIDEO, false, cc, Some(af), &[]));
    }

    /// `frames` images de `P0` (PCR avant chacune) ; à l'image `EVENT_FRAME`, une section SCTE-35 (juste
    /// après le PCR) et un PES ID3 au PTS de l'image, et un PES de `OTHER`. Rend (offset de la
    /// section, offset du PES ID3).
    fn half(&mut self, frames: u64, tag: u8, id3_extra: usize) -> (u64, u64) {
        self.tables();
        let mut at = (0, 0);
        for i in 0..frames {
            let t = P0 + i * STEP;
            self.pcr(t);
            if i == EVENT_FRAME {
                at.0 = self.psi(SCTE, &scte35_section(tag));
                at.1 = self.pes(ID3, 0xBD, t, &id3_tag(id3_extra));
                self.pes(OTHER, 0xBD, t, &id3_tag(0));
            }
            self.pes(VIDEO, 0xE0, t, &mpeg2_intra(100));
        }
        at
    }

    fn bytes(&self) -> Vec<u8> {
        self.packets.iter().flatten().copied().collect()
    }
}

fn events(idx: &TsIndex) -> Vec<EventRow> {
    idx.store().events(ReadLane::Query, 0, 1000, None).unwrap()
}

#[ma_trace::covers("SEG.EVENT.01")]
#[test]
fn tap_finds_id3_and_scte35() {
    let mut ts = Ts::default();
    // PES ID3 de plus de 4 096 octets : charge coupée, taille d'origine gardée.
    let (scte_at, id3_at) = ts.half(FRAMES, 7, 6_000);
    let (idx, _) = index_bytes(ts.bytes(), &IndexOptions::default());
    let got = events(&idx);
    assert_eq!(got.len(), 2, "{got:?}");
    let scte = got
        .iter()
        .find(|e| e.kind == EventKind::Scte35Section)
        .unwrap();
    let id3 = got.iter().find(|e| e.kind == EventKind::Id3).unwrap();
    assert_eq!(
        scte.source,
        EventSource::Bytes {
            offset: scte_at,
            track: u32::from(SCTE),
            seg: 0
        }
    );
    // Section entière, non décodée.
    assert_eq!(scte.payload, scte35_section(7));
    assert_eq!(scte.payload_len, 20);
    assert_eq!(scte.scheme.as_deref(), Some(SCTE35_SCHEME));
    assert_eq!(scte.value, None);
    assert_eq!(
        id3.source,
        EventSource::Bytes {
            offset: id3_at,
            track: u32::from(ID3),
            seg: 0
        }
    );
    let tag = id3_tag(6_000);
    assert_eq!(id3.payload.len(), MAX_EVENT_PAYLOAD);
    assert_eq!(id3.payload[..], tag[..MAX_EVENT_PAYLOAD]);
    assert_eq!(id3.payload_len as usize, tag.len());
    assert_eq!(id3.scheme.as_deref(), Some(ID3_SCHEME));
    assert_eq!(id3.value.as_deref(), Some("PRIV"));
    // Instant de l'unité dans le repère de sa piste (ID3 : son PTS) ; placé.
    let unit = idx
        .store()
        .units(u32::from(ID3), 0..u64::MAX)
        .unwrap()
        .into_iter()
        .find(|u| u.offset == id3_at)
        .unwrap();
    assert_eq!(id3.pts, unit.time);
    assert_eq!(unit.pts33, Some(P0 + EVENT_FRAME * STEP));
    assert!(id3.placed && scte.placed);
    // Les deux pistes restent des pistes de M8-0 (aucun second assemblage).
    assert_eq!(
        idx.store()
            .units(u32::from(SCTE), 0..u64::MAX)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        idx.store()
            .units(u32::from(OTHER), 0..u64::MAX)
            .unwrap()
            .len(),
        1
    );
}

#[ma_trace::covers("SEG.EVENT.01", "DATA.ALIGN.01")]
#[test]
fn events_follow_alignment_across_discontinuity() {
    let mut ts = Ts::default();
    let (scte0, id30) = ts.half(FRAMES, 1, 0);
    let cut = ts.offset();
    // 2e moitié : mêmes PTS et PCR bruts que la 1re (recouvrement total), discontinuité déclarée.
    let (scte1, id31) = ts.half(FRAMES, 2, 0);
    let opts = IndexOptions {
        discontinuities: Discontinuities::new(vec![cut]),
        ..IndexOptions::default()
    };
    let (idx, _) = index_bytes(ts.bytes(), &opts);
    let all = events(&idx);
    assert_eq!(all.len(), 4, "{all:?}");
    // PTS bruts identiques des deux côtés.
    let raw = |offset: u64| {
        idx.store()
            .units(u32::from(ID3), 0..u64::MAX)
            .unwrap()
            .into_iter()
            .find(|u| u.offset == offset)
            .unwrap()
            .pts33
    };
    assert_eq!(raw(id30), raw(id31));
    // Segments de piste distincts de part et d'autre.
    for e in &all {
        let EventSource::Bytes { offset, seg, .. } = e.source else {
            panic!("{e:?}");
        };
        assert_eq!(seg, u32::from(offset >= cut), "{e:?}");
    }
    let published = idx.with_video(VIDEO, ma_ts::VideoIndex::published).unwrap();
    assert_eq!(u64::from(published), 2 * FRAMES);
    let mut seen: Vec<u64> = Vec::new();
    for pres in 0..published {
        let d = idx
            .with_video(VIDEO, |v| v.decode_idx_of(pres))
            .flatten()
            .unwrap();
        let frame = idx.au(VIDEO, d).unwrap().unwrap().start.packet_offset;
        let al = idx.aligned(VIDEO, pres).unwrap();
        let units: Vec<(u32, u64)> = al
            .tracks
            .iter()
            .flat_map(|t| t.units.iter().map(|u| (u.pid, u.offset)))
            .collect();
        let got = idx.store().events_at(ReadLane::Nav, &units).unwrap();
        for e in &got {
            let EventSource::Bytes { offset, .. } = e.source else {
                panic!("{e:?}");
            };
            assert_eq!(
                offset >= cut,
                frame >= cut,
                "image {pres} (paquet {frame}) : événement de l'autre côté {e:?}"
            );
            seen.push(offset);
        }
    }
    // Chaque événement rendu par une image de son côté, une seule fois (l'ID3 et la section
    // commencent dans l'image `EVENT_FRAME` de leur moitié).
    seen.sort_unstable();
    let mut want = vec![scte0, id30, scte1, id31];
    want.sort_unstable();
    assert_eq!(seen, want);
}
