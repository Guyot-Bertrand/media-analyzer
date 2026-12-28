//! Références des images lues dans l'ordre de décodage, pour le DPB : ce que chacune garde, ses champs
//! regroupés, les images « non existantes » qu'elle suppose.
//!
//! Même parcours que [`crate::PocWalker`], depuis un point d'accès, mais plus strict : le DPB dépend de
//! toutes les images qui précèdent. Une image illisible, ou un saut de `frame_num` que le flux n'admet
//! pas, arrête donc le jugement jusqu'à une IDR ou un nouveau départ ([`RefsWalker::restart`]).

use ma_bits::Fast;
use ma_core::{Codec, KeptRef, Marking, PictureRefs, UnjudgedWhy};
use ma_h265::is_irap;

use crate::startcode::{is_slice, unit_type};
use crate::syntax::{Ctx, StoredParam, SyntaxContext, context, continues, param_kind, units};

/// Parcours des références d'un flux H.264 ou HEVC.
#[derive(Clone)]
pub struct RefsWalker {
    cx: SyntaxContext,
    /// Bit `i` : un SPS d'une autre couche (H.264, NAL 15) porte l'identifiant `i`.
    layer_sps: u32,
    state: State,
}

/// Ce qui dépend des images d'avant.
#[derive(Clone, Default)]
struct State {
    /// Une image a été lue.
    started: bool,
    /// Rien n'est sûr avant une image qui remet tout à zéro.
    lost: Option<UnjudgedWhy>,
    avc: ma_h264::PocState,
    /// `PrevRefFrameNum`.
    prev_ref_frame_num: u32,
    /// Dernière image, si c'est un premier champ.
    first_field: Option<Field>,
    /// Ce qui, en changeant, vide le DPB sans sortie (H.264 §C.4.4, H.265 §C.3.2).
    format: Option<Format>,
    hevc: ma_h265::PocState,
    /// HEVC : une fin de séquence précède l'image suivante.
    ended: bool,
    /// HEVC : `NoRaslOutputFlag` de la dernière IRAP.
    no_rasl_output: bool,
}

#[derive(Clone, Copy)]
struct Field {
    bottom: bool,
    /// 0 après une opération 5.
    frame_num: u32,
}

/// Ce qu'est une tranche.
enum Slice {
    /// La 1re d'une image.
    Picture(PictureRefs),
    /// Une autre de la même image.
    More,
    /// D'une image codée redondante (H.264), qui n'est pas décodée (§C.2.2).
    Redundant,
}

/// Largeur, hauteur, et ce qui fixe la taille du DPB.
#[derive(Clone, PartialEq, Eq)]
struct Format([u32; 6]);

impl RefsWalker {
    /// Parcours qui part des jeux `params`, en vigueur avant la 1re unité du point d'accès. `None` en
    /// MPEG-2, qui n'a pas de DPB.
    #[must_use]
    pub fn new(codec: Codec, params: &[StoredParam<'_>]) -> Option<RefsWalker> {
        (codec != Codec::Mpeg2).then(|| RefsWalker {
            cx: context(codec, params),
            layer_sps: 0,
            state: State::default(),
        })
    }

    /// État à garder pour reprendre à l'entrée suivante ([`RefsWalker::resume`]) ; les jeux de paramètres
    /// n'y sont pas.
    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        let s = &self.state;
        let field =
            |f: Option<Field>| f.map_or([0; 3], |f| [1, f.bottom.into(), f.frame_num.into()]);
        let mut v: Vec<i64> = vec![
            self.layer_sps.into(),
            s.started.into(),
            s.lost.map_or(-1, |w| w as i64),
            s.prev_ref_frame_num.into(),
            s.ended.into(),
            s.no_rasl_output.into(),
            s.hevc.to_raw().is_some().into(),
            s.hevc.to_raw().unwrap_or(0).into(),
        ];
        v.extend(s.avc.to_raw());
        v.extend(field(s.first_field));
        v.extend(s.format.iter().flat_map(|f| f.0).map(i64::from));
        v.iter().flat_map(|n| n.to_le_bytes()).collect()
    }

    /// Parcours qui continue celui dont `state` vient de [`RefsWalker::save`], avec les jeux en vigueur
    /// avant l'entrée suivante. `None` : octets abîmés, ou MPEG-2.
    #[must_use]
    pub fn resume(codec: Codec, params: &[StoredParam<'_>], state: &[u8]) -> Option<RefsWalker> {
        let mut w = RefsWalker::new(codec, params)?;
        let (words, []) = state.as_chunks::<8>() else {
            return None;
        };
        let v: Vec<i64> = words.iter().map(|b| i64::from_le_bytes(*b)).collect();
        let (head, format) = v.split_at_checked(16)?;
        let word = |i: usize| u32::try_from(head[i]).ok();
        w.layer_sps = word(0)?;
        w.state = State {
            started: head[1] != 0,
            lost: match usize::try_from(head[2]) {
                Ok(n) => Some(*UnjudgedWhy::ALL.get(n)?),
                Err(_) => None,
            },
            avc: ma_h264::PocState::from_raw(head[8..13].try_into().ok()?)?,
            prev_ref_frame_num: word(3)?,
            first_field: match head[13] {
                0 => None,
                _ => Some(Field {
                    bottom: head[14] != 0,
                    frame_num: word(15)?,
                }),
            },
            format: match format {
                [] => None,
                f => {
                    let f: Result<Vec<u32>, _> = f.iter().map(|&n| u32::try_from(n)).collect();
                    Some(Format(f.ok()?.try_into().ok()?))
                }
            },
            hevc: ma_h265::PocState::from_raw(match head[6] {
                0 => None,
                _ => Some(i32::try_from(head[7]).ok()?),
            }),
            ended: head[4] != 0,
            no_rasl_output: head[5] != 0,
        };
        Some(w)
    }

    /// Repart de l'entrée suivante, un point d'accès, avec les jeux de paramètres reçus : après une perte.
    pub fn restart(&mut self) {
        self.state = State::default();
    }

    /// Jeux de paramètres en Annexe B, reçus hors des entrées.
    pub fn sets(&mut self, units_of: &[u8]) {
        let codec = self.cx.codec();
        for (_, u) in units(codec, units_of) {
            let t = unit_type(codec, u[0]);
            if param_kind(codec, t).is_some() && (codec != Codec::Hevc || layer(u) == 0) {
                self.param(t, u);
            }
        }
    }

    /// Images codées de l'entrée suivante `au` : une, ou deux pour une paire de champs ; aucune si elle ne
    /// contient que des images redondantes (H.264) ou une autre couche (HEVC). `Err` : ni elles
    /// ni les suivantes ne se jugent, jusqu'à une IDR (HEVC : ou une BLA) ou un nouveau départ.
    ///
    /// # Errors
    /// `Unreadable` : en-tête ou jeux de paramètres illisibles, ou absents ; `Loss` : des images de
    /// référence manquent.
    pub fn next(&mut self, au: &[u8]) -> Result<Vec<PictureRefs>, UnjudgedWhy> {
        let r = self.read(au);
        if let Err(why) = r {
            self.state.lost = Some(why);
            self.state.first_field = None;
        }
        r
    }

    fn read(&mut self, au: &[u8]) -> Result<Vec<PictureRefs>, UnjudgedWhy> {
        let codec = self.cx.codec();
        let mut out = Vec::new();
        // Tranches qui ne sont pas à ranger, et tranches d'une image dont la 1re manque.
        let (mut aside, mut headless) = (false, false);
        for (_, u) in units(codec, au) {
            let t = unit_type(codec, u[0]);
            if codec == Codec::Hevc && layer(u) > 0 {
                aside |= is_slice(codec, t);
                continue;
            }
            if param_kind(codec, t).is_some() {
                self.param(t, u);
            } else if codec == Codec::H264 && t == 15 {
                self.layer_sps |= ids(u, 4).map_or(0, |[id]| 1u32.checked_shl(id).unwrap_or(0));
            } else if codec == Codec::Hevc && matches!(t, 36 | 37) {
                self.state.ended = true;
            } else if is_slice(codec, t) && (out.is_empty() || !continues(codec, u)) {
                let head = &u[..u.len().min(crate::MAX_SLICE_HEADER_BYTES)];
                let slice = match self.slice(head) {
                    // L'en-tête ne tient pas dans sa borne.
                    Err(UnjudgedWhy::Unreadable) if head.len() < u.len() => self.slice(u),
                    r => r,
                };
                match slice {
                    Ok(Slice::Picture(p)) => out.push(p),
                    Ok(Slice::Redundant) => aside = true,
                    Ok(Slice::More) => headless = true,
                    // Fin d'une image d'avant.
                    Err(_) if continues(codec, u) => headless = true,
                    Err(why) => return Err(why),
                }
            }
        }
        if out.is_empty() && (headless || !aside) {
            return Err(UnjudgedWhy::Unreadable);
        }
        Ok(out)
    }

    /// Jeu de paramètres. Un PPS qui cite le SPS d'une autre couche (H.264, annexes F à H) ne sert pas à
    /// la couche de base : il ne remplace pas le sien.
    fn param(&mut self, t: u8, u: &[u8]) {
        if let (Ctx::H264(c), 8) = (&self.cx.ctx, t)
            && let Some([_, sps]) = ids(u, 1)
            && self.layer_sps.checked_shr(sps).unwrap_or(0) & 1 == 1
            && u8::try_from(sps).is_ok_and(|id| c.sps(id).is_none())
        {
            return;
        }
        self.cx.parse(u, true, &mut Fast);
    }

    fn slice(&mut self, u: &[u8]) -> Result<Slice, UnjudgedWhy> {
        if self.cx.codec() == Codec::H264 {
            let s = self.cx.h264_refs(u).ok_or(UnjudgedWhy::Unreadable)?;
            let h = &s.header;
            if h.redundant_pic_cnt != 0 {
                return Ok(Slice::Redundant);
            }
            if h.first_mb != 0 || h.colour_plane_id != 0 {
                return Ok(Slice::More);
            }
            self.h264(&s).map(Slice::Picture)
        } else {
            let s = self.cx.hevc_refs(u).ok_or(UnjudgedWhy::Unreadable)?;
            if !s.header.first_slice_segment_in_pic {
                return Ok(Slice::More);
            }
            self.hevc(&s).map(Slice::Picture)
        }
    }

    fn h264(&mut self, s: &ma_h264::SliceRefs) -> Result<PictureRefs, UnjudgedWhy> {
        let Ctx::H264(cx) = &self.cx.ctx else {
            return Err(UnjudgedWhy::Unreadable);
        };
        let h = &s.header;
        let sps = u8::try_from(h.pps_id)
            .ok()
            .and_then(|id| cx.sps(cx.pps(id)?.sps_id))
            .filter(|_| h.stage == ma_h264::Stage::Full)
            .ok_or(UnjudgedWhy::Unreadable)?;
        let idr = s.nal_unit_type == 5;
        let st = &mut self.state;
        if idr {
            st.lost = None;
        } else if let Some(why) = st.lost {
            return Err(why);
        }
        let reference = s.nal_ref_idc != 0;
        let max = 1u32 << sps.log2_max_frame_num.min(16);
        let bottom = h.field_pic.then_some(h.bottom_field);
        // Un champ de référence et un champ qui n'en est pas une ne forment pas de paire (§3.36, §3.37),
        // mais tous les décodeurs les rangent ensemble : le compte le plus favorable au flux.
        let second_field = st.first_field.take().is_some_and(|f| {
            !idr && bottom == Some(!f.bottom) && f.frame_num == h.frame_num && !h.has_mmco5
        });
        // §7.4.3 : frame_num saute.
        let mut missing = 0;
        if idr {
            st.prev_ref_frame_num = 0;
        } else if st.started && h.frame_num != st.prev_ref_frame_num {
            missing = h.frame_num.wrapping_sub(st.prev_ref_frame_num + 1) & (max - 1);
        }
        if missing > 0 && !sps.gaps_in_frame_num_allowed {
            return Err(UnjudgedWhy::Loss);
        }
        let poc = st.avc.next(sps, s.nal_unit_type, s.nal_ref_idc, h).value();
        let frame_num = if h.has_mmco5 { 0 } else { h.frame_num };
        if reference {
            st.prev_ref_frame_num = frame_num;
        } else if missing > 0 || !st.started {
            // Au départ aussi : la référence qui précède n'est pas connue, mais son numéro l'est.
            st.prev_ref_frame_num = h.frame_num.wrapping_sub(1) & (max - 1);
        }
        st.first_field = bottom
            .filter(|_| !second_field)
            .map(|bottom| Field { bottom, frame_num });
        st.started = true;

        let r = sps.vui.as_ref().and_then(|v| v.restriction);
        let format = Format([
            sps.width_mbs,
            sps.height_map_units
                .saturating_mul(2 - u32::from(sps.frame_mbs_only)),
            r.map_or(u32::MAX, |r| r.max_dec_frame_buffering),
            sps.level_idc.into(),
            sps.profile_idc.into(),
            sps.constraint_flags.into(),
        ]);
        let changed = st
            .format
            .replace(format.clone())
            .is_some_and(|f| f != format);
        let marking = match &s.marking {
            Marking::Idr {
                no_output_of_prior,
                long_term,
            } => Marking::Idr {
                no_output_of_prior: *no_output_of_prior || changed,
                long_term: *long_term,
            },
            m => m.clone(),
        };
        Ok(PictureRefs {
            // §8.2.1 : après une opération 5, le plus petit des deux champs vaut 0.
            poc: if h.has_mmco5 { 0 } else { poc },
            reference,
            bottom,
            second_field,
            frame_num: h.frame_num,
            max_frame_num: max,
            missing,
            shown: true,
            marking,
        })
    }

    fn hevc(&mut self, s: &ma_h265::SliceRefs) -> Result<PictureRefs, UnjudgedWhy> {
        let Ctx::Hevc(cx) = &self.cx.ctx else {
            return Err(UnjudgedWhy::Unreadable);
        };
        let h = &s.header;
        let sps = u8::try_from(h.pps_id)
            .ok()
            .and_then(|id| cx.sps(cx.pps(id)?.sps_id))
            .filter(|_| h.stage == ma_h265::Stage::Full)
            .ok_or(UnjudgedWhy::Unreadable)?;
        let t = s.nal_unit_type;
        let st = &mut self.state;
        if (16..=20).contains(&t) {
            st.lost = None;
        } else if let Some(why) = st.lost {
            return Err(why);
        }
        // §8.1.3 : NoRaslOutputFlag.
        let ended = std::mem::take(&mut st.ended);
        let first = ended || !st.started;
        let restarts = is_irap(t) && (first || t != 21);
        if first {
            st.hevc = ma_h265::PocState::default();
        }
        st.started = true;
        let poc = st.hevc.next(sps, t, s.temporal_id, h);
        if is_irap(t) {
            st.no_rasl_output = restarts;
        }
        let format = Format([
            sps.width,
            sps.height,
            sps.max_dec_pic_buffering,
            sps.chroma_format_idc.into(),
            sps.bit_depth_luma.into(),
            sps.bit_depth_chroma.into(),
        ]);
        let changed = st
            .format
            .replace(format.clone())
            .is_some_and(|f| f != format);
        let marking = if restarts {
            Marking::Irap {
                no_output_of_prior: t == 21 || s.refs.no_output_of_prior_pics || changed,
            }
        } else {
            Marking::Keep(kept(sps, poc, &s.refs))
        };
        Ok(PictureRefs {
            poc,
            reference: true,
            shown: h.pic_output && !(matches!(t, 8 | 9) && st.no_rasl_output),
            marking,
            ..PictureRefs::default()
        })
    }
}

/// `nuh_layer_id` de l'unité HEVC `u`.
fn layer(u: &[u8]) -> u8 {
    (u[0] & 1) << 5 | u.get(1).map_or(0, |b| b >> 3)
}

/// Références que garde l'image de `PicOrderCntVal` `poc` (H.265 §8.3.2).
fn kept(sps: &ma_h265::Sps, poc: i32, refs: &ma_h265::RefSet) -> Vec<KeptRef> {
    let bits = sps.log2_max_poc_lsb.min(16);
    let lsb = poc & ((1 << bits) - 1);
    let short = refs
        .short
        .delta_poc
        .iter()
        .take(refs.short.num_delta_pocs());
    let short = short.map(|&d| KeptRef {
        poc: poc.saturating_add(d),
        lsb_bits: None,
    });
    let long = refs.long.iter().filter_map(|l| {
        let low = i64::from(l.lsb);
        Some(match l.msb_cycle {
            None => KeptRef {
                poc: i32::try_from(low).ok()?,
                lsb_bits: Some(bits),
            },
            Some(cycle) => KeptRef {
                poc: i64::try_from(cycle)
                    .ok()?
                    .checked_mul(1 << bits)
                    .and_then(|back| {
                        i32::try_from(i64::from(poc) - back - i64::from(lsb) + low).ok()
                    })?,
                lsb_bits: None,
            },
        })
    });
    short.chain(long).collect()
}

/// Les `N` premiers identifiants (`ue(v)`) de l'unité `u`, après `skip` octets.
fn ids<const N: usize>(u: &[u8], skip: usize) -> Option<[u32; N]> {
    let rbsp = ma_bits::rbsp(&u[..u.len().min(crate::MAX_SLICE_HEADER_BYTES)]);
    let mut bits = ma_bits::BitReader::new(rbsp.data.get(skip..)?);
    let mut out = [0; N];
    for id in &mut out {
        *id = bits.ue().ok()?;
    }
    Some(out)
}
