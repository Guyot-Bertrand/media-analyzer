//! Fabrique d'unités MPEG-2 pour les tests : chaque unité est écrite champ à champ avec
//! `BitWriter`, octet de code compris (sans `00 00 01`), puis alignée par des zéros
//! (`next_start_code`). Partagée avec `tests/trace_oracle.rs`.

#![allow(dead_code)] // chaque utilisateur n'en prend qu'une partie
#![allow(clippy::struct_excessive_bools)] // un drapeau par élément de syntaxe

use ma_bits::BitWriter;

fn b(v: bool) -> u64 {
    u64::from(v)
}

/// Aligne sur l'octet par des zéros et rend les octets (sans le bit d'arrêt de `finish`).
pub fn bytes(mut w: BitWriter) -> Vec<u8> {
    let pad = (8 - w.bits() % 8) % 8;
    w.u(u32::try_from(pad).unwrap(), 0);
    let mut v = w.finish();
    v.pop();
    v
}

/// Matrice de quantification de test : 8, 9, 10…
pub fn matrix(first: u8) -> Vec<u8> {
    (0..64u8).map(|i| first.wrapping_add(i).max(1)).collect()
}

/// `sequence_header` (§6.2.2.1).
#[derive(Debug, Clone)]
pub struct SeqB {
    pub h: u16,
    pub v: u16,
    pub aspect: u8,
    pub rate: u8,
    pub bit_rate: u32,
    pub marker: bool,
    pub vbv: u16,
    pub constrained: bool,
    pub intra: Option<Vec<u8>>,
    pub non_intra: Option<Vec<u8>>,
}

impl SeqB {
    /// 720×576, 4:3, 25 i/s, 9 Mbit/s.
    pub fn sd() -> Self {
        Self {
            h: 720,
            v: 576,
            aspect: 2,
            rate: 3,
            bit_rate: 22500,
            marker: true,
            vbv: 112,
            constrained: false,
            intra: None,
            non_intra: None,
        }
    }
}

pub fn seq_bytes(s: &SeqB) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 0xB3);
    w.u(12, u64::from(s.h));
    w.u(12, u64::from(s.v));
    w.u(4, u64::from(s.aspect));
    w.u(4, u64::from(s.rate));
    w.u(18, u64::from(s.bit_rate));
    w.u(1, b(s.marker));
    w.u(10, u64::from(s.vbv));
    w.u(1, b(s.constrained));
    for m in [&s.intra, &s.non_intra] {
        w.u(1, b(m.is_some()));
        for &q in m.iter().flat_map(|m| m.iter()) {
            w.u(8, u64::from(q));
        }
    }
    bytes(w)
}

/// `sequence_extension` (§6.2.2.3).
#[derive(Debug, Clone)]
pub struct SeqExtB {
    pub pl: u8,
    pub progressive: bool,
    pub chroma: u8,
    pub h_ext: u8,
    pub v_ext: u8,
    pub br_ext: u16,
    pub marker: bool,
    pub vbv_ext: u8,
    pub low_delay: bool,
    pub n: u8,
    pub d: u8,
}

impl SeqExtB {
    /// MP@ML, entrelacé, 4:2:0.
    pub fn mp_ml() -> Self {
        Self {
            pl: 0x48,
            progressive: false,
            chroma: 1,
            h_ext: 0,
            v_ext: 0,
            br_ext: 0,
            marker: true,
            vbv_ext: 0,
            low_delay: false,
            n: 0,
            d: 0,
        }
    }
}

fn ext_head(w: &mut BitWriter, id: u8) {
    w.u(8, 0xB5);
    w.u(4, u64::from(id));
}

pub fn seq_ext_bytes(e: &SeqExtB) -> Vec<u8> {
    let mut w = BitWriter::new();
    ext_head(&mut w, 1);
    w.u(8, u64::from(e.pl));
    w.u(1, b(e.progressive));
    w.u(2, u64::from(e.chroma));
    w.u(2, u64::from(e.h_ext));
    w.u(2, u64::from(e.v_ext));
    w.u(12, u64::from(e.br_ext));
    w.u(1, b(e.marker));
    w.u(8, u64::from(e.vbv_ext));
    w.u(1, b(e.low_delay));
    w.u(2, u64::from(e.n));
    w.u(5, u64::from(e.d));
    bytes(w)
}

/// `sequence_display_extension` (§6.2.2.4).
#[derive(Debug, Clone)]
pub struct DisplayB {
    pub format: u8,
    pub colour: Option<[u8; 3]>,
    pub w: u16,
    pub h: u16,
    pub marker: bool,
}

pub fn display_bytes(d: &DisplayB) -> Vec<u8> {
    let mut w = BitWriter::new();
    ext_head(&mut w, 2);
    w.u(3, u64::from(d.format));
    w.u(1, b(d.colour.is_some()));
    for &c in d.colour.iter().flatten() {
        w.u(8, u64::from(c));
    }
    w.u(14, u64::from(d.w));
    w.u(1, b(d.marker));
    w.u(14, u64::from(d.h));
    bytes(w)
}

/// `quant_matrix_extension` (§6.2.3.2) : intra, non intra, chroma intra, chroma non intra.
pub fn quant_bytes(m: &[Option<Vec<u8>>; 4]) -> Vec<u8> {
    let mut w = BitWriter::new();
    ext_head(&mut w, 3);
    for m in m {
        w.u(1, b(m.is_some()));
        for &q in m.iter().flatten() {
            w.u(8, u64::from(q));
        }
    }
    bytes(w)
}

/// Extension `id` de charge `bits` (champs écrits tels quels).
pub fn ext_bytes(id: u8, bits: &[(u32, u64)]) -> Vec<u8> {
    let mut w = BitWriter::new();
    ext_head(&mut w, id);
    for &(n, v) in bits {
        w.u(n, v);
    }
    bytes(w)
}

/// `group_of_pictures_header` (§6.2.2.6).
#[derive(Debug, Clone)]
pub struct GopB {
    pub drop: bool,
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub pictures: u8,
    pub marker: bool,
    pub closed: bool,
    pub broken: bool,
}

impl GopB {
    /// 10:00:00:12, fermé.
    pub fn ten() -> Self {
        Self {
            drop: false,
            hours: 10,
            minutes: 0,
            seconds: 0,
            pictures: 12,
            marker: true,
            closed: true,
            broken: false,
        }
    }
}

pub fn gop_bytes(g: &GopB) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 0xB8);
    w.u(1, b(g.drop));
    w.u(5, u64::from(g.hours));
    w.u(6, u64::from(g.minutes));
    w.u(1, b(g.marker));
    w.u(6, u64::from(g.seconds));
    w.u(6, u64::from(g.pictures));
    w.u(1, b(g.closed));
    w.u(1, b(g.broken));
    bytes(w)
}

/// `picture_header` (§6.2.3).
#[derive(Debug, Clone)]
pub struct PicB {
    pub tr: u16,
    pub ty: u8,
    pub vbv_delay: u16,
    /// `full_pel_*_vector`, `*_f_code` (écrits pour les types 2 et 3, ou 3).
    pub fwd: (bool, u8),
    pub bwd: (bool, u8),
    pub extra: Vec<u8>,
}

impl PicB {
    pub fn of(tr: u16, ty: u8) -> Self {
        Self {
            tr,
            ty,
            vbv_delay: 0xFFFF,
            fwd: (false, 7),
            bwd: (false, 7),
            extra: Vec::new(),
        }
    }
}

pub fn pic_bytes(p: &PicB) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 0x00);
    w.u(10, u64::from(p.tr));
    w.u(3, u64::from(p.ty));
    w.u(16, u64::from(p.vbv_delay));
    if p.ty == 2 || p.ty == 3 {
        w.u(1, b(p.fwd.0));
        w.u(3, u64::from(p.fwd.1));
    }
    if p.ty == 3 {
        w.u(1, b(p.bwd.0));
        w.u(3, u64::from(p.bwd.1));
    }
    for &e in &p.extra {
        w.u(1, 1);
        w.u(8, u64::from(e));
    }
    w.u(1, 0);
    bytes(w)
}

/// `picture_coding_extension` (§6.2.3.1).
#[derive(Debug, Clone)]
pub struct PceB {
    pub f: [[u8; 2]; 2],
    pub dc: u8,
    pub structure: u8,
    /// `top_field_first`, `frame_pred_frame_dct`, `concealment_motion_vectors`,
    /// `q_scale_type`, `intra_vlc_format`, `alternate_scan`, `repeat_first_field`,
    /// `chroma_420_type`, `progressive_frame`.
    pub flags: [bool; 9],
    /// `v_axis`, `field_sequence`, `sub_carrier`, `burst_amplitude`, `sub_carrier_phase`.
    pub composite: Option<(bool, u8, bool, u8, u8)>,
}

impl PceB {
    /// Image entière, champ du haut d'abord.
    pub fn frame() -> Self {
        Self {
            f: [[15, 15], [15, 15]],
            dc: 0,
            structure: 3,
            flags: [true, false, false, false, false, false, false, false, false],
            composite: None,
        }
    }
}

pub fn pce_bytes(p: &PceB) -> Vec<u8> {
    let mut w = BitWriter::new();
    ext_head(&mut w, 8);
    for f in p.f.iter().flatten() {
        w.u(4, u64::from(*f));
    }
    w.u(2, u64::from(p.dc));
    w.u(2, u64::from(p.structure));
    for f in p.flags {
        w.u(1, b(f));
    }
    w.u(1, b(p.composite.is_some()));
    if let Some((v, fs, sc, ba, ph)) = p.composite {
        w.u(1, b(v));
        w.u(3, u64::from(fs));
        w.u(1, b(sc));
        w.u(7, u64::from(ba));
        w.u(8, u64::from(ph));
    }
    bytes(w)
}

/// `slice` (§6.2.4) : en-tête puis octets de macroblocs écrits tels quels.
#[derive(Debug, Clone)]
pub struct SliceB {
    pub pos: u8,
    /// `slice_vertical_position_extension` (images de plus de 2 800 lignes).
    pub ext: Option<u8>,
    pub priority_breakpoint: Option<u8>,
    pub q: u8,
    /// `intra_slice`, `slice_picture_id_enable`, `slice_picture_id`.
    pub slice_ext: Option<(bool, bool, u8)>,
    pub extra: Vec<u8>,
    pub mb: Vec<u8>,
}

impl SliceB {
    pub fn row(pos: u8) -> Self {
        Self {
            pos,
            ext: None,
            priority_breakpoint: None,
            q: 5,
            slice_ext: None,
            extra: Vec::new(),
            mb: vec![0x8B, 0x5A, 0x01, 0x40],
        }
    }
}

pub fn slice_bytes(s: &SliceB) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, u64::from(s.pos));
    if let Some(e) = s.ext {
        w.u(3, u64::from(e));
    }
    if let Some(p) = s.priority_breakpoint {
        w.u(7, u64::from(p));
    }
    w.u(5, u64::from(s.q));
    if let Some((intra, enable, id)) = s.slice_ext {
        w.u(1, 1);
        w.u(1, b(intra));
        w.u(1, b(enable));
        w.u(6, u64::from(id));
    }
    for &e in &s.extra {
        w.u(1, 1);
        w.u(8, u64::from(e));
    }
    w.u(1, 0);
    for &m in &s.mb {
        w.u(8, u64::from(m));
    }
    bytes(w)
}

/// `user_data` (§6.2.2.2.2) : code B2 puis la charge.
pub fn user_data_bytes(payload: &[u8]) -> Vec<u8> {
    let mut v = vec![0xB2];
    v.extend_from_slice(payload);
    v
}

/// Unité `bytes` derrière `00 00 01`.
pub fn push(es: &mut Vec<u8>, bytes: &[u8]) {
    es.extend([0, 0, 1]);
    es.extend_from_slice(bytes);
}
