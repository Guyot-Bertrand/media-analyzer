//! Grilles des tranches et des tiles d'une entrée ([`super::au_data`], IMG.GRID.01) : les
//! en-têtes de tranche sont relevés image par image pendant la lecture de l'entrée, puis
//! chaque image a sa grille sous les jeux qu'active sa 1re tranche, tels que le contexte les
//! tient après la lecture de l'entrée (même règle que l'interprétabilité de l'image : jeux
//! reçus et `core_ok`). Images d'une entrée H.264 : séparées par la règle de §7.4.1.2.4 ;
//! HEVC : `first_slice_segment_in_pic_flag` ; MPEG-2 : `picture_header`.
//!
//! Seules les tranches dont l'en-tête est lu jusqu'aux champs d'image (`Stage::Picture` :
//! H.264 `field_pic_flag` et `bottom_field_flag`, HEVC `slice_segment_address`) sont placées ;
//! une tranche lue moins loin (données coupées) aurait une adresse ou une parité par défaut et
//! serait placée à tort : elle est absente de la grille.
//!
//! Mémoire et calcul d'un appel bornés : au plus [`MAX_GRIDS`] images par entrée ont une grille
//! (une image, ou une paire de champs) ; les tranches des images suivantes, flux fautif, sont
//! ignorées. Chaque grille est elle-même bornée par `MAX_GRID_BLOCKS`.

use ma_core::{PictureType, SliceGrid, TileGrid};

use super::{Activated, MAX_DETAILED_UNITS, Parsed, SyntaxContext, mpeg2_picture_type};

/// Images d'une entrée qui reçoivent une grille : une image, ou les deux champs d'une paire.
pub(super) const MAX_GRIDS: usize = 2;

/// Tranches d'une image codée (image ou champ).
enum Pic {
    /// Type de NAL et `nal_ref_idc` de la 1re tranche, puis les tranches primaires.
    H264 {
        nal_unit_type: u8,
        nal_ref_idc: u8,
        slices: Vec<ma_h264::SliceHeader>,
    },
    /// PPS de la 1re tranche, puis les segments placés.
    Hevc {
        pps_id: u32,
        slices: Vec<ma_h265::SliceHeader>,
    },
    /// `picture_structure` (3 sans extension de codage : MPEG-1), type d'image, lignes.
    Mpeg2 {
        structure: u8,
        picture: PictureType,
        rows: Vec<u16>,
    },
}

/// Tranches relevées, image par image.
#[derive(Default)]
pub(super) struct Grids {
    pics: Vec<Pic>,
    /// Tranches relevées, bornées à [`MAX_DETAILED_UNITS`] : la mémoire d'un appel reste
    /// bornée quelle que soit l'entrée ; au-delà, les tranches sont ignorées.
    slices: usize,
    /// Une image de plus que [`MAX_GRIDS`] a commencé : la suite de l'entrée est ignorée.
    full: bool,
}

/// La tranche H.264 `h` (de type de NAL `t`, `nal_ref_idc` `r`) ouvre-t-elle une autre image
/// que celle de `first` ? Règle de §7.4.1.2.4 (1re unité VCL d'une nouvelle image primaire),
/// qui ne dépend pas de l'ordre des tranches dans l'image (ASO).
fn h264_new_picture(
    first: (u8, u8, &ma_h264::SliceHeader),
    t: u8,
    r: u8,
    h: &ma_h264::SliceHeader,
) -> bool {
    let (ft, fr, f) = first;
    f.frame_num != h.frame_num
        || f.pps_id != h.pps_id
        || f.field_pic != h.field_pic
        || f.bottom_field != h.bottom_field
        || (fr == 0) != (r == 0)
        || f.poc_lsb != h.poc_lsb
        || f.delta_poc_bottom != h.delta_poc_bottom
        || f.delta_poc != h.delta_poc
        || (ft == 5) != (t == 5)
        || f.idr_pic_id != h.idr_pic_id
}

impl Grids {
    /// Relève l'unité `p` de l'entrée.
    pub(super) fn unit(&mut self, p: &Parsed) {
        let is_slice = matches!(
            p,
            Parsed::H264(ma_h264::Parsed {
                unit: ma_h264::Unit::Slice(_),
                ..
            }) | Parsed::Hevc(ma_h265::Parsed {
                unit: ma_h265::Unit::Slice(_),
                ..
            }) | Parsed::Mpeg2(ma_mpeg2v::Parsed {
                unit: ma_mpeg2v::Unit::Slice { .. },
                ..
            })
        );
        if self.full {
            return;
        }
        if is_slice {
            if self.slices >= MAX_DETAILED_UNITS {
                return;
            }
            self.slices += 1;
        }
        match p {
            Parsed::H264(ma_h264::Parsed {
                nal_unit_type,
                nal_ref_idc,
                unit: ma_h264::Unit::Slice(h),
                ..
            }) => self.h264(*nal_unit_type, *nal_ref_idc, h),
            Parsed::Hevc(ma_h265::Parsed {
                unit: ma_h265::Unit::Slice(h),
                ..
            }) => {
                if (h.first_slice_segment_in_pic || self.pics.is_empty())
                    && !self.open(Pic::Hevc {
                        pps_id: h.pps_id,
                        slices: Vec::new(),
                    })
                {
                    return;
                }
                if h.stage >= ma_h265::Stage::Picture
                    && let Some(Pic::Hevc { slices, .. }) = self.pics.last_mut()
                {
                    slices.push(*h);
                }
            }
            Parsed::Mpeg2(m) => self.mpeg2(m.unit),
            _ => {}
        }
    }

    /// Ouvre l'image `pic` ; faux (et la suite de l'entrée ignorée) au-delà de [`MAX_GRIDS`].
    fn open(&mut self, pic: Pic) -> bool {
        if self.pics.len() >= MAX_GRIDS {
            self.full = true;
            return false;
        }
        self.pics.push(pic);
        true
    }

    fn h264(&mut self, t: u8, r: u8, h: &ma_h264::SliceHeader) {
        // Les tranches redondantes appartiennent à l'image primaire sans la redessiner.
        if h.redundant_pic_cnt > 0 || h.stage < ma_h264::Stage::Picture {
            return;
        }
        let same = match self.pics.last() {
            Some(Pic::H264 {
                nal_unit_type,
                nal_ref_idc,
                slices,
            }) => slices
                .first()
                .is_some_and(|f| !h264_new_picture((*nal_unit_type, *nal_ref_idc, f), t, r, h)),
            _ => false,
        };
        if same {
            if let Some(Pic::H264 { slices, .. }) = self.pics.last_mut() {
                slices.push(*h);
            }
        } else {
            self.open(Pic::H264 {
                nal_unit_type: t,
                nal_ref_idc: r,
                slices: vec![*h],
            });
        }
    }

    fn mpeg2(&mut self, unit: ma_mpeg2v::Unit) {
        match unit {
            ma_mpeg2v::Unit::Picture {
                picture_coding_type,
                ..
            } => {
                self.open(Pic::Mpeg2 {
                    structure: 3,
                    picture: mpeg2_picture_type(picture_coding_type),
                    rows: Vec::new(),
                });
            }
            ma_mpeg2v::Unit::PictureCodingExtension {
                picture_structure, ..
            } => {
                if let Some(Pic::Mpeg2 { structure, .. }) = self.pics.last_mut() {
                    *structure = picture_structure;
                }
            }
            ma_mpeg2v::Unit::Slice {
                vertical_position, ..
            } => {
                if let Some(Pic::Mpeg2 { rows, .. }) = self.pics.last_mut() {
                    rows.push(vertical_position);
                }
            }
            _ => {}
        }
    }

    /// Grilles des images relevées sous les jeux de `cx` (au plus [`MAX_GRIDS`]), et tiles de
    /// la 1re image (HEVC).
    pub(super) fn finish(self, cx: &SyntaxContext) -> (Vec<SliceGrid>, Option<TileGrid>) {
        let mut grids = Vec::with_capacity(self.pics.len());
        let mut tiles = None;
        for pic in &self.pics {
            match (pic, &cx.ctx) {
                (Pic::H264 { slices, .. }, super::Ctx::H264(c)) => {
                    let a = cx.activated(slices[0].pps_id);
                    if let Some((sps, pps)) = usable(&a, |s| c.sps(s), |p| c.pps(p)) {
                        grids.push(ma_h264::slice_grid(sps, pps, slices));
                    }
                }
                (Pic::Hevc { pps_id, slices }, super::Ctx::Hevc(c)) => {
                    let a = cx.activated(*pps_id);
                    if let Some((sps, pps)) = usable(&a, |s| c.sps(s), |p| c.pps(p)) {
                        grids.push(ma_h265::slice_grid(sps, pps, slices));
                        if grids.len() == 1 {
                            // Tiles invalides (`tile_grid` vide) : pas de tiles.
                            tiles = Some(ma_h265::tile_grid(sps, pps)).filter(|t| t.count() > 0);
                        }
                    }
                }
                (
                    Pic::Mpeg2 {
                        structure,
                        picture,
                        rows,
                    },
                    super::Ctx::Mpeg2(c),
                ) => {
                    if let Some(seq) = c.sequence() {
                        let mut g = ma_mpeg2v::slice_grid(seq, *structure, rows);
                        for s in &mut g.slices {
                            s.picture = *picture;
                        }
                        grids.push(g);
                    }
                }
                _ => {}
            }
        }
        (grids, tiles)
    }
}

/// SPS et PPS qu'active une tranche, s'ils sont reçus et `core_ok` ([`Activated::usable`]).
fn usable<'a, S, P>(
    a: &Activated,
    sps: impl Fn(u8) -> Option<&'a S>,
    pps: impl Fn(u8) -> Option<&'a P>,
) -> Option<(&'a S, &'a P)> {
    if !a.usable {
        return None;
    }
    Some((sps(a.sps?)?, pps(a.pps?)?))
}
