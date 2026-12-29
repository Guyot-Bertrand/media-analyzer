//! Corpus de conformité vidéo (M8e, Tâche 1) : entrées de feature `conf`.
//!
//! La plupart des entrées sortent telles quelles de l'encodeur (paramètres choisis par
//! `x265_params`, `x264_flags` et `color_args`). Les autres (feature `conf_edit`) sont encodées
//! puis retouchées dans le TS par [`derive_conformance`] (recette choisie par le nom) : chaque PES
//! porte une access unit (muxeur `mpegts` de `FFmpeg`), seules les access units modifiées sont
//! réécrites, dans leurs propres paquets, avec leur PCR et leur indicateur d'accès aléatoire.
//!
//! La lecture des champs (SPS, en-tête de slice, SEI) est écrite ici, sans les analyseurs du
//! projet : le corpus sert à les juger. Elle ne lit que ce que produisent libx264, libx265 et
//! `mpeg2video`, et refuse le reste.

use std::path::Path;

use anyhow::{Context, bail, ensure};
use ma_ts::testutil::pes_bytes;

use super::{
    Entry, TS_PACKET, VIDEO_PID, annexb_units, encode, escape, h264_type, hevc_type, probe,
    probe_raw, tmp_path, unescape,
};
use crate::inject;

/// Access unit touchée par `hevc_suffix_early` et `mpeg2_no_picture_ext` (rang de décodage).
const EDITED_AU: usize = 5;

// ---------------------------------------------------------------------------------------------
// Access units d'un TS
// ---------------------------------------------------------------------------------------------

/// Unité d'un ES à codes de début ; `start` : zéros et code de début qui la précèdent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Unit {
    pub(super) start: Vec<u8>,
    pub(super) data: Vec<u8>,
}

/// Access unit (un PES) : horodatages et unités.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Au {
    pub(super) pts: u64,
    /// DTS effectif (le PTS si le PES n'en porte pas).
    pub(super) dts: u64,
    pub(super) units: Vec<Unit>,
}

impl Au {
    fn split(pts: u64, dts: u64, es: &[u8]) -> Au {
        let mut last = 0;
        let mut units: Vec<Unit> = annexb_units(es)
            .into_iter()
            .map(|(p, u)| {
                let start = es[last..p].to_vec();
                last = p + u.len();
                Unit {
                    start,
                    data: u.to_vec(),
                }
            })
            .collect();
        // Octets nuls de fin : gardés avec la dernière unité.
        if let Some(u) = units.last_mut() {
            u.data.extend_from_slice(&es[last..]);
        }
        Au { pts, dts, units }
    }

    pub(super) fn es(&self) -> Vec<u8> {
        self.units
            .iter()
            .flat_map(|u| [u.start.as_slice(), &u.data].concat())
            .collect()
    }

    fn position(&self, what: &str, ok: impl Fn(&[u8]) -> bool) -> anyhow::Result<usize> {
        self.units
            .iter()
            .position(|u| ok(&u.data))
            .with_context(|| format!("unité absente : {what}"))
    }

    fn types(&self, of: fn(&[u8]) -> Option<u8>) -> Vec<u8> {
        self.units.iter().filter_map(|u| of(&u.data)).collect()
    }
}

/// PES vidéo d'un TS : son access unit et ses paquets (rangs dans le fichier).
struct Pes {
    au: Au,
    slots: Vec<usize>,
}

fn video_pes(ts: &[u8]) -> anyhow::Result<Vec<Pes>> {
    let mut raw: Vec<(Vec<usize>, Vec<u8>)> = Vec::new();
    for (i, p) in ts.as_chunks::<TS_PACKET>().0.iter().enumerate() {
        let packet = ma_ts::parse_packet(p)
            .map_err(|err| anyhow::anyhow!("paquet {i} illisible : {err:?}"))?;
        if packet.header.pid != VIDEO_PID {
            continue;
        }
        if packet.header.pusi {
            raw.push((Vec::new(), Vec::new()));
        }
        let (slots, bytes) = raw.last_mut().context("vidéo sans début de PES")?;
        slots.push(i);
        bytes.extend_from_slice(packet.payload);
    }
    raw.into_iter()
        .map(|(slots, bytes)| {
            let h = ma_ts::parse_pes_header(&bytes)
                .map_err(|err| anyhow::anyhow!("en-tête PES illisible : {err:?}"))?;
            let pts = h.pts.context("PES sans PTS")?;
            let es = bytes.get(h.header_len..).unwrap_or_default();
            Ok(Pes {
                au: Au::split(pts, h.dts.unwrap_or(pts), es),
                slots,
            })
        })
        .collect()
}

pub(super) fn access_units(ts: &[u8]) -> anyhow::Result<Vec<Au>> {
    Ok(video_pes(ts)?.into_iter().map(|p| p.au).collect())
}

/// Paquet vidéo : `af` (drapeaux, puis PCR s'il y en a un) gardé en tête, `payload` à la fin,
/// bourrage entre les deux.
#[allow(
    clippy::cast_possible_truncation,
    reason = "longueurs bornées par le paquet"
)]
fn video_packet(pusi: bool, cc: u8, af: &[u8], payload: &[u8]) -> [u8; TS_PACKET] {
    let mut p = [0xFF; TS_PACKET];
    p[0] = 0x47;
    p[1] = u8::from(pusi) << 6 | (VIDEO_PID >> 8) as u8;
    p[2] = (VIDEO_PID & 0xFF) as u8;
    p[3] = cc & 0x0F;
    if !payload.is_empty() {
        p[3] |= 0x10;
    }
    let at = TS_PACKET - payload.len();
    if at > 4 {
        p[3] |= 0x20;
        p[4] = (at - 5) as u8;
        if at > 5 {
            p[5] = 0;
            p[5..5 + af.len()].copy_from_slice(af);
        }
    }
    p[at..].copy_from_slice(payload);
    p
}

/// Paquets d'un PES réécrit dans ceux d'origine (`old`) : PCR et indicateur d'accès aléatoire
/// gardés sur place, paquets ajoutés à la suite s'il en manque, retirés s'il y en a trop (sauf un
/// porteur de PCR, qui reste sans charge utile).
fn repack(old: &[&[u8]], pes: &[u8]) -> Vec<[u8; TS_PACKET]> {
    let mut out = Vec::new();
    let mut rest = pes;
    let mut slot = 0;
    while slot < old.len() || !rest.is_empty() {
        let af: &[u8] = match old.get(slot) {
            Some(p) if p[3] & 0x20 != 0 && p[4] >= 7 && p[5] & 0x10 != 0 => &p[5..12],
            Some(p) if p[3] & 0x20 != 0 && p[4] >= 1 && p[5] & 0x40 != 0 => &p[5..6],
            _ => &[],
        };
        let cap = TS_PACKET - 4 - if af.is_empty() { 0 } else { 1 + af.len() };
        let (now, later) = rest.split_at(rest.len().min(cap));
        if !now.is_empty() || af.len() == 7 {
            out.push(video_packet(slot == 0, 0, af, now));
        }
        rest = later;
        slot += 1;
    }
    out
}

/// TS dont les access units vidéo sont modifiées par `edit` ; les paquets des access units
/// intactes et des autres PID sont gardés, les compteurs de continuité de la vidéo renumérotés.
pub(super) fn edit_ts(
    ts: &[u8],
    edit: impl FnOnce(&mut Vec<Au>) -> anyhow::Result<()>,
) -> anyhow::Result<Vec<u8>> {
    let packets = ts.as_chunks::<TS_PACKET>().0;
    let source = video_pes(ts)?;
    let mut aus: Vec<Au> = source.iter().map(|p| p.au.clone()).collect();
    edit(&mut aus)?;
    ensure!(aus.len() == source.len(), "nombre d'access units changé");
    let mut new: Vec<Vec<[u8; TS_PACKET]>> = packets.iter().map(|p| vec![*p]).collect();
    for (pes, au) in source.iter().zip(&aus) {
        if pes.au == *au {
            continue;
        }
        let old: Vec<&[u8]> = pes.slots.iter().map(|&i| packets[i].as_slice()).collect();
        let dts = (au.dts != au.pts).then_some(au.dts);
        let done = repack(&old, &pes_bytes(Some(au.pts), dts, &au.es()));
        let last = pes.slots.len() - 1;
        for (k, &i) in pes.slots.iter().enumerate() {
            new[i] = if k == last {
                done.get(k..).unwrap_or_default().to_vec()
            } else {
                done.get(k).copied().into_iter().collect()
            };
        }
    }
    let first = source.first().context("aucune vidéo")?.slots[0];
    let mut cc = packets[first][3].wrapping_sub(1);
    let mut out = Vec::with_capacity(ts.len());
    for mut p in new.into_iter().flatten() {
        if inject::pid(&p) == VIDEO_PID {
            cc = cc.wrapping_add(u8::from(p[3] & 0x10 != 0));
            p[3] = p[3] & 0xF0 | cc & 0x0F;
        }
        out.extend(p);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Champs
// ---------------------------------------------------------------------------------------------

/// Bits d'une unité sans octets d'émulation, avec une position de lecture.
pub(super) struct Bits {
    pub(super) bits: Vec<bool>,
    pub(super) at: usize,
}

impl Bits {
    /// Unité `unit` (en-tête compris), lue à partir de l'octet `skip`.
    pub(super) fn new(unit: &[u8], skip: usize) -> Bits {
        Bits {
            bits: unescape(unit)
                .iter()
                .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 == 1))
                .collect(),
            at: skip * 8,
        }
    }

    pub(super) fn u(&mut self, n: usize) -> anyhow::Result<u32> {
        let v = self
            .bits
            .get(self.at..self.at + n)
            .context("champ au-delà de l'unité")?
            .iter()
            .fold(0, |a, &b| a << 1 | u32::from(b));
        self.at += n;
        Ok(v)
    }

    fn flag(&mut self) -> anyhow::Result<bool> {
        Ok(self.u(1)? == 1)
    }

    fn ue(&mut self) -> anyhow::Result<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            ensure!(zeros < 32, "ue illisible");
        }
        Ok((1 << zeros) - 1 + self.u(zeros)?)
    }

    /// Unité réécrite (octets d'émulation refaits ; bits complétés à l'octet).
    pub(super) fn unit(&self) -> Vec<u8> {
        let bytes: Vec<u8> = self
            .bits
            .chunks(8)
            .map(|c| (0..8).fold(0, |a, i| a << 1 | u8::from(c.get(i) == Some(&true))))
            .collect();
        escape(&bytes)
    }
}

/// Champs d'un SPS H.264 qu'il faut pour lire `pic_order_cnt_lsb`.
#[derive(Debug, Clone, Copy)]
struct PocBits {
    frame_num: usize,
    lsb: usize,
}

fn h264_poc_bits(sps: &[u8]) -> anyhow::Result<PocBits> {
    let mut b = Bits::new(sps, 1);
    let profile = b.u(8)?;
    b.u(16)?;
    b.ue()?;
    if profile == 100 {
        // 4:2:0, 8 bits, sans contournement ni matrices.
        ensure!(b.u(7)? == 0b010_1100, "SPS High inattendu");
    }
    let frame_num = b.ue()? as usize + 4;
    ensure!(b.ue()? == 0, "pic_order_cnt_type 0 attendu");
    let lsb = b.ue()? as usize + 4;
    b.ue()?;
    b.flag()?;
    b.ue()?;
    b.ue()?;
    ensure!(b.flag()?, "frame_mbs_only_flag 1 attendu");
    Ok(PocBits { frame_num, lsb })
}

/// Slice H.264 lue jusqu'à `pic_order_cnt_lsb` (position gardée devant le champ).
fn at_poc_lsb(slice: &[u8], p: PocBits) -> anyhow::Result<Bits> {
    let mut b = Bits::new(slice, 1);
    b.ue()?;
    b.ue()?;
    b.ue()?;
    b.u(p.frame_num)?;
    if h264_type(slice) == Some(5) {
        b.ue()?;
    }
    Ok(b)
}

/// `pic_order_cnt_lsb` de chaque access unit H.264.
fn h264_pocs(aus: &[Au]) -> anyhow::Result<(PocBits, Vec<u32>)> {
    let first = aus.first().context("aucune access unit")?;
    let sps = first.position("SPS", |u| h264_type(u) == Some(7))?;
    let p = h264_poc_bits(&first.units[sps].data)?;
    let pocs = aus
        .iter()
        .map(|au| {
            let s = au.position("slice", is_h264_slice)?;
            at_poc_lsb(&au.units[s].data, p)?.u(p.lsb)
        })
        .collect::<anyhow::Result<_>>()?;
    Ok((p, pocs))
}

fn is_h264_slice(u: &[u8]) -> bool {
    matches!(h264_type(u), Some(1 | 5))
}

fn is_hevc_slice(u: &[u8]) -> bool {
    hevc_type(u).is_some_and(|t| t < 32)
}

fn is_picture_coding_extension(u: &[u8]) -> bool {
    u.len() > 1 && u[0] == 0xB5 && u[1] >> 4 == 8
}

/// SPS HEVC lu jusqu'à `field_seq_flag` (position gardée devant le champ).
struct HevcVui {
    bits: Bits,
    /// `transfer_characteristics`, s'il est déclaré.
    transfer: Option<u32>,
}

/// VUI d'un SPS HEVC de libx265, jusqu'à `field_seq_flag` (une sous-couche, ni listes de
/// quantification, ni PCM, ni RPS dans le SPS, VUI présente).
fn hevc_vui(sps: &[u8]) -> anyhow::Result<HevcVui> {
    // En-tête d'unité, premier octet du SPS, `profile_tier_level` (12 octets).
    let mut b = Bits::new(sps, 15);
    b.ue()?;
    ensure!(b.ue()? == 1, "4:2:0 attendu");
    b.ue()?;
    b.ue()?;
    if b.flag()? {
        for _ in 0..4 {
            b.ue()?;
        }
    }
    for _ in 0..3 {
        b.ue()?;
    }
    // Une sous-couche : une seule série, quel que soit le drapeau.
    b.flag()?;
    for _ in 0..3 + 6 {
        b.ue()?;
    }
    ensure!(!b.flag()?, "listes de quantification non prévues");
    b.u(2)?;
    ensure!(!b.flag()?, "PCM non prévu");
    ensure!(b.ue()? == 0, "RPS dans le SPS non prévus");
    ensure!(!b.flag()?, "références à long terme non prévues");
    b.u(2)?;
    ensure!(b.flag()?, "VUI attendue");
    if b.flag()? && b.u(8)? == 255 {
        b.u(32)?;
    }
    if b.flag()? {
        b.flag()?;
    }
    let mut transfer = None;
    if b.flag()? {
        b.u(4)?;
        if b.flag()? {
            b.u(8)?;
            transfer = Some(b.u(8)?);
            b.u(8)?;
        }
    }
    if b.flag()? {
        b.ue()?;
        b.ue()?;
    }
    b.flag()?;
    Ok(HevcVui { bits: b, transfer })
}

/// Rang, dans l'unité sans émulation, du 1er octet de `profile_tier_level` d'un VPS ou d'un SPS.
fn ptl_at(unit: &[u8]) -> Option<usize> {
    match hevc_type(unit) {
        Some(32) => Some(6),
        Some(33) => Some(3),
        _ => None,
    }
}

/// `profile_tier_level` de chaque VPS et SPS HEVC modifié par `f` (12 octets).
fn edit_ptl(aus: &mut [Au], f: impl Fn(&mut [u8])) -> anyhow::Result<()> {
    let mut n = 0;
    for u in aus.iter_mut().flat_map(|a| &mut a.units) {
        if let Some(at) = ptl_at(&u.data) {
            let mut raw = unescape(&u.data);
            f(raw.get_mut(at..at + 12).context("VPS ou SPS coupé")?);
            u.data = escape(&raw);
            n += 1;
        }
    }
    ensure!(n >= 2, "VPS et SPS attendus");
    Ok(())
}

/// Chaque SPS H.264 remplacé par `f`.
fn edit_h264_sps(
    aus: &mut [Au],
    f: impl Fn(&[u8]) -> anyhow::Result<Vec<u8>>,
) -> anyhow::Result<()> {
    let mut n = 0;
    for u in aus.iter_mut().flat_map(|a| &mut a.units) {
        if h264_type(&u.data) == Some(7) {
            u.data = f(&u.data)?;
            n += 1;
        }
    }
    ensure!(n > 0, "aucun SPS");
    Ok(())
}

/// SPS High (100) réécrit en Main (77), qui n'a pas les champs de chroma, de profondeur et de
/// matrices : 7 bits retirés après `seq_parameter_set_id`.
fn high_sps_as_main(sps: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut b = Bits::new(sps, 1);
    ensure!(b.u(8)? == 100, "profil High attendu");
    b.u(16)?;
    b.ue()?;
    let at = b.at;
    ensure!(b.u(7)? == 0b010_1100, "SPS High inattendu");
    b.bits.drain(at..at + 7);
    // Bits d'arrêt et de bourrage refaits à la nouvelle longueur.
    let stop = b.bits.iter().rposition(|&x| x).context("SPS vide")?;
    b.bits.truncate(stop + 1);
    let mut out = b.unit();
    out[1] = 77;
    Ok(out)
}

/// SEI HEVC « recovery point » (type 6) : `recovery_poc_cnt`, `exact_match_flag` = 0,
/// `broken_link_flag` = 0. libx265 n'en écrit pas en rafraîchissement intra.
fn hevc_recovery_sei(poc_cnt: u32) -> Vec<u8> {
    // se(v) d'une valeur positive : ue(2v - 1).
    let code = 2 * poc_cnt;
    let len = 32 - code.leading_zeros();
    let mut bits = vec![false; len as usize - 1];
    bits.extend((0..len).rev().map(|i| code >> i & 1 == 1));
    bits.extend([false, false]);
    if !bits.len().is_multiple_of(8) {
        bits.push(true);
    }
    let payload: Vec<u8> = bits
        .chunks(8)
        .map(|c| (0..8).fold(0, |a, i| a << 1 | u8::from(c.get(i) == Some(&true))))
        .collect();
    let mut raw = vec![39 << 1, 1, 6, u8::try_from(payload.len()).unwrap_or(0)];
    raw.extend(payload);
    raw.push(0x80);
    escape(&raw)
}

fn is_hevc_sei(u: &[u8], payload_type: u8) -> bool {
    hevc_type(u) == Some(39) && u.get(2) == Some(&payload_type)
}

// ---------------------------------------------------------------------------------------------
// Retouches
// ---------------------------------------------------------------------------------------------

/// Paire d'access units (`i` avant `j` en décodage) dont `i` suit immédiatement `j` en
/// présentation, dans le 2e GOP : échanger leurs PTS n'en met aucun avant son DTS.
fn swap_pair(aus: &[Au], gop: usize) -> anyhow::Result<(usize, usize)> {
    let mut order: Vec<usize> = (0..aus.len()).collect();
    order.sort_by_key(|&i| aus[i].pts);
    order
        .windows(2)
        .map(|w| (w[1], w[0]))
        .filter(|&(i, j)| i < j && i > gop)
        .min()
        .context("aucune paire d'images réordonnées")
}

/// La 1re image sans référence du 2e GOP prend le `pic_order_cnt_lsb` de l'image qui la précède en
/// présentation.
fn duplicate_poc(aus: &mut [Au], gop: usize) -> anyhow::Result<()> {
    let (p, pocs) = h264_pocs(aus)?;
    let unreferenced = |u: &Unit| is_h264_slice(&u.data) && u.data[0] & 0x60 == 0;
    let k = (gop..aus.len())
        .find(|&k| aus[k].units.iter().any(unreferenced))
        .context("aucune image sans référence")?;
    let before = (0..k)
        .filter(|&i| aus[i].pts < aus[k].pts)
        .max_by_key(|&i| aus[i].pts)
        .context("aucune image avant")?;
    for u in &mut aus[k].units {
        if is_h264_slice(&u.data) {
            let mut b = at_poc_lsb(&u.data, p)?;
            for i in 0..p.lsb {
                b.bits[b.at + i] = pocs[before] >> (p.lsb - 1 - i) & 1 == 1;
            }
            u.data = b.unit();
        }
    }
    Ok(())
}

/// Retouche de l'entrée `e` (feature `conf_edit`), choisie par son nom.
fn derive_conformance(e: &Entry, aus: &mut [Au]) -> anyhow::Result<()> {
    let gop = e.gop as usize;
    match e.name.as_str() {
        // Encodé en trames par libx265 (`interlace`) à la taille de l'image, puis déclaré en
        // images : `field_seq_flag` = 0, `pic_struct` = 3 (trame haute, puis basse).
        "hevc_interlaced_frames" => {
            for u in aus.iter_mut().flat_map(|a| &mut a.units) {
                if hevc_type(&u.data) == Some(33) {
                    let mut b = hevc_vui(&u.data)?.bits;
                    let at = b.at;
                    ensure!(b.flag()?, "field_seq_flag 1 attendu");
                    b.bits[at] = false;
                    u.data = b.unit();
                } else if is_hevc_sei(&u.data, 1) {
                    u.data[4] = u.data[4] & 0x0F | 0x30;
                }
            }
        }
        "hevc_recovery" => {
            for k in (gop..aus.len()).step_by(gop) {
                let at = aus[k].position("slice", is_hevc_slice)?;
                aus[k].units.insert(
                    at,
                    Unit {
                        start: vec![0, 0, 1],
                        data: hevc_recovery_sei(e.gop - 1),
                    },
                );
            }
        }
        // `general_level_idc` : 5.0 (150).
        "hevc_level_fast" => edit_ptl(aus, |p| p[11] = 150)?,
        // `general_profile_idc` = 1 et compatibilité Main ajoutée à Main 10.
        "hevc_main_10bits" => edit_ptl(aus, |p| {
            p[0] = p[0] & 0xE0 | 1;
            p[1] |= 0x40;
        })?,
        // Encodé en Main (CABAC), sans drapeau de contrainte : Baseline, pas Constrained Baseline.
        "h264_baseline_cabac" => edit_h264_sps(aus, |sps| {
            ensure!(sps[1] == 77, "profil Main attendu");
            let mut out = sps.to_vec();
            (out[1], out[2]) = (66, 0);
            Ok(out)
        })?,
        "h264_main_8x8" => edit_h264_sps(aus, high_sps_as_main)?,
        "mpeg2_no_picture_ext" => {
            let au = &mut aus[EDITED_AU];
            let at = au.position("picture_coding_extension", is_picture_coding_extension)?;
            au.units.remove(at);
        }
        "ts_no_aud" => {
            for au in aus.iter_mut() {
                au.units.retain(|u| h264_type(&u.data) != Some(9));
            }
        }
        "h264_pts_swapped" => {
            let (i, j) = swap_pair(aus, gop)?;
            (aus[i].pts, aus[j].pts) = (aus[j].pts, aus[i].pts);
        }
        "h264_dup_poc" => duplicate_poc(aus, gop)?,
        // IDR du 2e GOP : SPS, PPS, AUD, slice.
        "h264_aud_late" => {
            let au = &mut aus[gop];
            let from = au.position("AUD", |u| h264_type(u) == Some(9))?;
            let aud = au.units.remove(from);
            let to = au.position("PPS", |u| h264_type(u) == Some(8))?;
            au.units.insert(to + 1, aud);
        }
        // Dernière image du 1er GOP : `end_of_seq` entre ses deux slices.
        "h264_eos_middle" => {
            let au = &mut aus[gop - 1];
            let at = au.position("slice", is_h264_slice)?;
            ensure!(
                au.units.get(at + 1).is_some_and(|u| is_h264_slice(&u.data)),
                "deux slices attendues"
            );
            au.units.insert(
                at + 1,
                Unit {
                    start: vec![0, 0, 1],
                    data: vec![0x0A],
                },
            );
        }
        "hevc_suffix_early" => {
            let au = &mut aus[EDITED_AU];
            let from = au.position("SEI suffixe", |u| hevc_type(u) == Some(40))?;
            let sei = au.units.remove(from);
            let to = au.position("slice", is_hevc_slice)?;
            au.units.insert(to, sei);
        }
        other => bail!("{other} : pas de retouche de conformité"),
    }
    Ok(())
}

/// Encode l'entrée `e`, puis la retouche ([`derive_conformance`]) et applique ses injections TS.
pub(super) fn make(e: &Entry, dest: &Path) -> anyhow::Result<()> {
    encode(e, dest)?;
    let part = tmp_path(dest);
    let mut ts = std::fs::read(&part)?;
    if e.has("conf_edit") {
        ts = edit_ts(&ts, |aus| derive_conformance(e, aus))?;
    }
    // Les opérations de ces entrées visent tout le PID : pas d'instant, donc pas de débit.
    inject::apply(&mut ts, e.muxrate.unwrap_or(0), &e.inject)?;
    std::fs::write(&part, ts)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Vérification
// ---------------------------------------------------------------------------------------------

/// Ce que déclare l'encodeur, lu par `ffprobe` : (champs du flux, valeur attendue).
fn declared(e: &Entry) -> Option<(&'static str, &'static str)> {
    Some(match e.name.as_str() {
        "hevc_hdr10" | "hevc_pq_bare" | "hevc_cll_incoherent" => {
            ("stream=color_transfer,color_primaries", "smpte2084,bt2020")
        }
        // `hevc_hlg14_sei` : `ffprobe` rend la valeur de la SEI 147 ; la VUI (14) est lue à part.
        "hevc_hlg18" | "hevc_hlg14_sei" => (
            "stream=color_transfer,color_primaries",
            "arib-std-b67,bt2020",
        ),
        "h264_level_rate" | "h264_level_fast" => ("stream=level", "40"),
        "hevc_level_fast" => ("stream=level", "150"),
        "hevc_main_10bits" => ("stream=pix_fmt", "yuv420p10le"),
        "mpeg2_ml_oversize" => ("stream=level", "8"),
        _ => return None,
    })
}

/// Entrée de feature `conf` : ce qu'elle déclare et, unité par unité, son défaut (et lui seul).
pub(super) fn verify(e: &Entry, path: &Path) -> anyhow::Result<()> {
    if let Some((what, want)) = declared(e) {
        let got = probe(path, what, &[])?;
        ensure!(got == want, "{} : {what} {got} au lieu de {want}", e.name);
    }
    if e.has("size_change") {
        return Ok(());
    }
    verify_hdr_sei(e, path)?;
    let ts = std::fs::read(path)?;
    let aus = access_units(&ts)?;
    ensure!(
        aus.len() == e.frames as usize,
        "{} : {} access units",
        e.name,
        aus.len()
    );
    ensure!(
        aus.iter().all(|a| a.pts >= a.dts),
        "{} : PTS avant le DTS",
        e.name
    );
    verify_defect(e, &aus, &ts).with_context(|| format!("{} : défaut attendu absent", e.name))
}

/// SEI de mastering et de lumière (`max_cll` du manifeste) lues par `ffprobe` sur la 1re image.
fn verify_hdr_sei(e: &Entry, path: &Path) -> anyhow::Result<()> {
    if e.codec != "hevc" {
        return Ok(());
    }
    let text = probe_raw(
        path,
        "frame_side_data=max_luminance,min_luminance,max_content,max_average",
        &["-read_intervals", "%+#1"],
    )?;
    let got: Vec<&str> = text
        .split([',', '\n'])
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .collect();
    let want: Vec<&str> = match &e.max_cll {
        Some(cll) => ["50/10000", "10000000/10000"]
            .into_iter()
            .chain(cll.split(','))
            .collect(),
        None => Vec::new(),
    };
    ensure!(
        got == want,
        "{} : SEI HDR {got:?} au lieu de {want:?}",
        e.name
    );
    Ok(())
}

/// Rangs de décodage des access units qui satisfont `ok`.
fn ranks(aus: &[Au], ok: impl Fn(&Au) -> bool) -> Vec<usize> {
    (0..aus.len()).filter(|&i| ok(&aus[i])).collect()
}

/// (images au POC en double, images voisines en présentation dont le POC recule), GOP par GOP.
fn poc_faults(aus: &[Au], gop: usize) -> anyhow::Result<(usize, usize)> {
    let (_, pocs) = h264_pocs(aus)?;
    let (mut dups, mut back) = (0, 0);
    for start in (0..aus.len()).step_by(gop) {
        let mut order: Vec<usize> = (start..aus.len().min(start + gop)).collect();
        order.sort_by_key(|&i| aus[i].pts);
        dups += order
            .windows(2)
            .filter(|w| pocs[w[0]] == pocs[w[1]])
            .count();
        back += order.windows(2).filter(|w| pocs[w[0]] > pocs[w[1]]).count();
    }
    Ok((dups, back))
}

/// `pic_struct` de la SEI `pic_timing` de chaque image, en ordre de présentation : les deux
/// valeurs de `want` en alternance.
fn verify_pic_structs(aus: &[Au], want: [u8; 2]) -> anyhow::Result<()> {
    let mut shown: Vec<&Au> = aus.iter().collect();
    shown.sort_by_key(|a| a.pts);
    let got: Vec<Option<u8>> = shown
        .iter()
        .map(|a| {
            let sei = a.units.iter().find(|u| is_hevc_sei(&u.data, 1))?;
            Some(sei.data.get(4)? >> 4)
        })
        .collect();
    ensure!(
        got.iter()
            .zip(want.iter().cycle())
            .all(|(g, w)| *g == Some(*w)),
        "pic_struct {got:?} au lieu de {want:?}"
    );
    Ok(())
}

fn verify_defect(e: &Entry, aus: &[Au], ts: &[u8]) -> anyhow::Result<()> {
    let gop = e.gop as usize;
    let gops: Vec<usize> = (0..aus.len()).step_by(gop).collect();
    let idr = |a: &Au| a.types(h264_type).contains(&5);
    let rai_count = || {
        let packets = ts.as_chunks::<TS_PACKET>().0.iter();
        packets.filter(|p| inject::random_access(*p)).count()
    };
    match e.name.as_str() {
        "hevc_hlg14_sei" => {
            let with = ranks(aus, |a| {
                a.units
                    .iter()
                    .any(|u| is_hevc_sei(&u.data, 147) && u.data.get(4) == Some(&18))
            });
            ensure!(!with.is_empty(), "SEI 147 = 18 absente");
            let sps = aus[0].position("SPS", |u| hevc_type(u) == Some(33))?;
            let vui = hevc_vui(&aus[0].units[sps].data)?.transfer;
            ensure!(vui == Some(14), "transfert {vui:?} dans la VUI");
        }
        // Trames haute et basse en alternance ; images, trame haute d'abord.
        "hevc_interlaced_fields" => verify_pic_structs(aus, [1, 2])?,
        "hevc_interlaced_frames" => verify_pic_structs(aus, [3, 3])?,
        "hevc_recovery" => {
            let irap = ranks(aus, |a| {
                a.types(hevc_type).iter().any(|t| (16..=23).contains(t))
            });
            let sei = ranks(aus, |a| a.units.iter().any(|u| is_hevc_sei(&u.data, 6)));
            ensure!(
                irap == [0] && sei == gops[1..],
                "IRAP {irap:?}, SEI {sei:?}"
            );
        }
        "h264_baseline_cabac" => {
            // PPS : identifiants (deux ue nuls), puis `entropy_coding_mode_flag`.
            let at = aus[0].position("PPS", |u| h264_type(u) == Some(8))?;
            let pps = &aus[0].units[at].data;
            ensure!(pps[1] >> 5 == 0b111, "CABAC attendu");
        }
        "mpeg2_no_picture_ext" => {
            let without = ranks(aus, |a| {
                !a.units.iter().any(|u| is_picture_coding_extension(&u.data))
            });
            ensure!(without == [EDITED_AU], "extension absente de {without:?}");
        }
        "ts_no_aud" => {
            let with = ranks(aus, |a| a.types(h264_type).contains(&9));
            ensure!(with.is_empty(), "AUD sur {with:?}");
        }
        "ts_no_rai" => {
            ensure!(ranks(aus, idr) == gops, "une IDR par GOP attendue");
            ensure!(rai_count() == 0, "indicateur d'accès aléatoire présent");
        }
        "ts_rap_6s" | "ts_rap_mean_3s" => {
            ensure!(ranks(aus, idr) == gops, "une IDR par GOP attendue");
            ensure!(rai_count() == gops.len(), "un indicateur par IDR attendu");
        }
        "h264_pts_swapped" => {
            let got = poc_faults(aus, gop)?;
            ensure!(got == (0, 1), "POC (doubles, reculs) {got:?}");
        }
        "h264_dup_poc" => {
            let got = poc_faults(aus, gop)?;
            ensure!(got == (1, 0), "POC (doubles, reculs) {got:?}");
        }
        "h264_aud_late" => {
            let late = ranks(aus, |a| a.types(h264_type).first() != Some(&9));
            let types = aus[gop].types(h264_type);
            ensure!(
                late == [gop] && types.starts_with(&[7, 8, 9]),
                "AUD tardif sur {late:?} ({types:?})"
            );
        }
        "h264_eos_middle" => {
            let with = ranks(aus, |a| a.types(h264_type).contains(&10));
            let types = aus[gop - 1].types(h264_type);
            ensure!(
                with == [gop - 1] && types.ends_with(&[1, 10, 1]),
                "fin de séquence sur {with:?} ({types:?})"
            );
        }
        "hevc_suffix_early" => {
            let early = ranks(aus, |a| a.types(hevc_type).last() != Some(&40));
            ensure!(early == [EDITED_AU], "SEI suffixe avancée sur {early:?}");
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_ts::testutil::{AfSpec, packet};

    fn au(pts: u64, units: &[&[u8]]) -> Au {
        Au {
            pts,
            dts: pts,
            units: units
                .iter()
                .map(|u| Unit {
                    start: vec![0, 0, 0, 1],
                    data: u.to_vec(),
                })
                .collect(),
        }
    }

    /// TS de trois access units, la 1re et la 3e à indicateur d'accès aléatoire et PCR.
    fn small_ts() -> Vec<u8> {
        let mut out = packet(0x1000, true, 0, None, &[0; 20]).to_vec();
        let mut cc = 7;
        for (k, len) in [(0u64, 400usize), (1, 150), (2, 300)] {
            let au = au(9000 + 3600 * k, &[&[9, 0xF0], &vec![0x41; len]]);
            let pes = pes_bytes(Some(au.pts), None, &au.es());
            let pcr = ma_core::Pcr {
                base: 3600 * k,
                ext: 0,
            };
            let af = AfSpec {
                random_access: k != 1,
                pcr: Some(pcr),
                ..AfSpec::default()
            };
            let (head, tail) = pes.split_at(pes.len().min(176));
            out.extend(packet(VIDEO_PID, true, cc, Some(af), head));
            cc += 1;
            for c in tail.chunks(184) {
                out.extend(packet(VIDEO_PID, false, cc, Some(AfSpec::default()), c));
                cc += 1;
            }
        }
        out
    }

    #[test]
    fn untouched_access_units_keep_their_bytes() {
        let ts = small_ts();
        assert_eq!(edit_ts(&ts, |_| Ok(())).unwrap(), ts);
    }

    #[test]
    fn edited_access_unit_keeps_pcr_indicator_and_continuity() {
        let ts = small_ts();
        // L'AU 0 grandit de deux paquets, l'AU 2 n'en a plus qu'un.
        let out = edit_ts(&ts, |aus| {
            aus[0].units[1].data = vec![0x41; 800];
            aus[2].units[1].data = vec![0x41; 10];
            aus[2].pts += 1;
            Ok(())
        })
        .unwrap();
        let aus = access_units(&out).unwrap();
        assert_eq!(aus.len(), 3);
        assert_eq!(aus[0].units[1].data, vec![0x41; 800]);
        assert_eq!(aus[1], access_units(&ts).unwrap()[1]);
        assert_eq!((aus[2].pts, aus[2].dts), (9000 + 7201, 9000 + 7200));
        let video: Vec<&[u8; TS_PACKET]> = out
            .as_chunks::<TS_PACKET>()
            .0
            .iter()
            .filter(|p| inject::pid(*p) == VIDEO_PID)
            .collect();
        for w in video.windows(2) {
            assert_eq!((w[0][3] + 1) & 0x0F, w[1][3] & 0x0F);
        }
        let pcrs = |ts: &[u8]| -> Vec<(u8, u64)> {
            ts.as_chunks::<TS_PACKET>()
                .0
                .iter()
                .filter_map(|p| Some((p[5], inject::pcr_of(p)?)))
                .collect()
        };
        assert_eq!(pcrs(&out), pcrs(&ts));
        // Un paquet à PCR sans charge utile restante est gardé.
        let old = packet(
            VIDEO_PID,
            false,
            0,
            Some(AfSpec {
                pcr: Some(ma_core::Pcr { base: 5, ext: 0 }),
                ..AfSpec::default()
            }),
            &[1; 176],
        );
        let kept = repack(&[&old, &old, &small_ts()[..188]], &[0; 100]);
        assert_eq!(kept.len(), 2);
        assert_eq!((kept[1][3], kept[1][4]), (0x20, 183));
    }

    #[test]
    fn main_sps_loses_the_high_fields() {
        // profile 100, contraintes 0, niveau 30, sps_id 0, 4:2:0 8 bits, puis log2_max_frame_num 4,
        // POC type 0, lsb 6 bits, 3 références, pas de trous, 40 x 23 macroblocs, images.
        let text = "1 010 1 1 0 0 1 1 011 00100 0 00000101000 000010111 1 1 0 0 1";
        let bits: Vec<bool> = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| c == '1')
            .collect();
        let tail = Bits { bits, at: 0 }.unit();
        let high = [&[0x67, 100, 0, 30][..], &tail].concat();
        let main = high_sps_as_main(&high).unwrap();
        assert_eq!(main[..4], [0x67, 77, 0, 30]);
        let (a, b) = (h264_poc_bits(&high).unwrap(), h264_poc_bits(&main).unwrap());
        assert_eq!((a.frame_num, a.lsb), (4, 6));
        assert_eq!((b.frame_num, b.lsb), (4, 6));
        // Le bit d'arrêt recule des 7 bits retirés.
        let stop = |u: &[u8]| Bits::new(u, 0).bits.iter().rposition(|&b| b);
        assert_eq!(stop(&main).unwrap() + 7, stop(&high).unwrap());
        assert!(high_sps_as_main(&main).is_err());
    }

    #[test]
    fn recovery_sei_bits() {
        // se(24) = ue(47) = 00000110000, exact_match 0, broken_link 0, puis 1 et bourrage.
        assert_eq!(
            hevc_recovery_sei(24),
            [0x4E, 0x01, 6, 2, 0b0000_0110, 0b0000_0100, 0x80]
        );
    }

    #[test]
    fn swapped_pair_is_reordered_and_after_the_first_gop() {
        // Décodage I0 P3 b1 b2, deux fois.
        let pts = [0, 3, 1, 2, 4, 7, 5, 6];
        let aus: Vec<Au> = pts.iter().map(|&p| au(p, &[])).collect();
        assert_eq!(swap_pair(&aus, 4).unwrap(), (5, 7));
    }
}
