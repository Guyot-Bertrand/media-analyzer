//! Unités H.264 fabriquées.

use ma_bits::{BitWriter, escape};

/// SPS 320 × 192, niveau 3.0, POC de type 2 ; `flags` : octet des drapeaux de contrainte.
pub fn sps(profile_idc: u8, flags: u8) -> Vec<u8> {
    SpsB {
        profile_idc,
        flags,
        ..SpsB::default()
    }
    .bytes()
}

pub struct SpsB {
    pub profile_idc: u8,
    pub flags: u8,
    pub level_idc: u8,
    pub id: u32,
    pub chroma: u32,
    pub depth: u32,
    pub ref_frames: u32,
    pub frame_mbs_only: bool,
}

impl Default for SpsB {
    fn default() -> Self {
        SpsB {
            profile_idc: 100,
            flags: 0,
            level_idc: 30,
            id: 0,
            chroma: 1,
            depth: 8,
            ref_frames: 1,
            frame_mbs_only: true,
        }
    }
}

impl SpsB {
    pub fn bytes(&self) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(8, 0x67);
        w.u(8, u64::from(self.profile_idc));
        w.u(8, u64::from(self.flags));
        w.u(8, u64::from(self.level_idc));
        w.ue(self.id);
        if matches!(
            self.profile_idc,
            100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128
        ) {
            w.ue(self.chroma);
            if self.chroma == 3 {
                w.u(1, 0);
            }
            w.ue(self.depth - 8);
            w.ue(self.depth - 8);
            w.u(2, 0);
        }
        w.ue(0); // log2_max_frame_num_minus4
        w.ue(2); // pic_order_cnt_type
        w.ue(self.ref_frames);
        w.u(1, 0);
        w.ue(19);
        w.ue(if self.frame_mbs_only { 11 } else { 5 });
        w.u(1, u64::from(self.frame_mbs_only));
        if !self.frame_mbs_only {
            w.u(1, 0);
        }
        w.u(1, 1);
        w.u(1, 0); // rognage
        w.u(1, 0); // VUI
        escape(&w.finish())
    }
}

/// PPS 0 du SPS 0 ; `t8x8` : `transform_8x8_mode_flag` = 1 (absent sinon).
pub fn pps(cabac: bool, t8x8: bool) -> Vec<u8> {
    PpsB {
        cabac,
        t8x8,
        ..PpsB::default()
    }
    .bytes()
}

#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe
#[derive(Default)]
pub struct PpsB {
    pub id: u32,
    pub sps_id: u32,
    pub cabac: bool,
    pub t8x8: bool,
    pub groups_minus1: u32,
    pub weighted: bool,
    pub redundant: bool,
}

impl PpsB {
    pub fn bytes(&self) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(8, 0x68);
        w.ue(self.id);
        w.ue(self.sps_id);
        w.u(1, u64::from(self.cabac));
        w.u(1, 0);
        w.ue(self.groups_minus1);
        if self.groups_minus1 > 0 {
            w.ue(0); // entrelacé
            for _ in 0..=self.groups_minus1 {
                w.ue(1);
            }
        }
        w.ue(0);
        w.ue(0);
        w.u(1, u64::from(self.weighted));
        w.u(2, 0);
        w.se(0);
        w.se(0);
        w.se(0);
        w.u(1, 0);
        w.u(1, 0);
        w.u(1, u64::from(self.redundant));
        if self.t8x8 {
            w.u(1, 1);
            w.u(1, 0);
            w.se(0);
        }
        escape(&w.finish())
    }
}

/// Slice (`nal` 1 ou 5) du PPS 0.
pub fn slice(nal: u8, first_mb: u32, slice_type: u32) -> Vec<u8> {
    slice_of(nal, first_mb, slice_type, 0, None)
}

/// Slice du PPS `pps_id` ; `redundant` : `redundant_pic_cnt`, si le PPS l'annonce.
pub fn slice_of(
    nal: u8,
    first_mb: u32,
    slice_type: u32,
    pps_id: u32,
    redundant: Option<u32>,
) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 0x60 | u64::from(nal));
    w.ue(first_mb);
    w.ue(slice_type);
    w.ue(pps_id);
    w.u(4, 0); // frame_num
    if nal == 5 {
        w.ue(0); // idr_pic_id
    }
    if let Some(r) = redundant {
        w.ue(r);
    }
    w.u(32, 0xA5A5_A5A5);
    escape(&w.finish())
}

pub fn aud() -> Vec<u8> {
    vec![0x09, 0xF0]
}

/// SEI d'un message de 4 octets par type.
pub fn sei(types: &[u8]) -> Vec<u8> {
    let mut v = vec![0x06];
    for t in types {
        v.extend_from_slice(&[*t, 4, 0x51, 0x52, 0x53, 0x54]);
    }
    v.push(0x80);
    v
}

pub const END_OF_SEQ: [u8; 1] = [0x0A];
pub const END_OF_STREAM: [u8; 1] = [0x0B];
