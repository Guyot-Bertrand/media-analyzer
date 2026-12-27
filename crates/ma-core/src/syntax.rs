//! Interprétation d'un champ de syntaxe : nom normatif ou message traduisible ; données de
//! séquence et d'image tirées de la syntaxe.

use crate::{Codec, PictureType};

/// Identifiant Fluent et au plus quatre paramètres entiers, dans l'ordre de `MsgDef::params`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label {
    pub id: &'static str,
    pub args: [i64; 4],
}

/// Interprétation d'une valeur lue (« High », « 4.0 », « réservé »…).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interp {
    /// Nom normatif, non traduit (D7).
    Name(&'static str),
    Msg(Label),
}

/// Code temporel d'une image (horodatage d'horloge d'une SEI `pic_timing` H.264, ou
/// `time_code` HEVC et MPEG-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Timecode {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u16,
    /// Images sautées pour compenser une cadence NTSC (« drop frame »).
    pub drop_frame: bool,
}

/// Genre d'un jeu de paramètres vidéo (D3) ; MPEG-2 : bloc de séquence (en-tête et extensions
/// qui le suivent) et en-tête de GOP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamKind {
    Vps,
    Sps,
    Pps,
    Mpeg2Sequence,
    Mpeg2Gop,
}

impl ParamKind {
    /// Code stable (0 à 4), pour la base de travail.
    #[must_use]
    pub fn code(self) -> u8 {
        match self {
            ParamKind::Vps => 0,
            ParamKind::Sps => 1,
            ParamKind::Pps => 2,
            ParamKind::Mpeg2Sequence => 3,
            ParamKind::Mpeg2Gop => 4,
        }
    }

    /// Inverse de [`ParamKind::code`] ; `None` pour un code inconnu.
    #[must_use]
    pub fn from_code(c: u8) -> Option<ParamKind> {
        Some(match c {
            0 => ParamKind::Vps,
            1 => ParamKind::Sps,
            2 => ParamKind::Pps,
            3 => ParamKind::Mpeg2Sequence,
            4 => ParamKind::Mpeg2Gop,
            _ => return None,
        })
    }
}

/// Rapport `num:den` (rapport d'aspect, fréquence d'images).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ratio {
    pub num: u32,
    pub den: u32,
}

impl Ratio {
    /// `num:den` réduit ; `None` si un terme est nul ou si le résultat dépasse `u32`.
    #[must_use]
    pub fn reduced(num: u64, den: u64) -> Option<Ratio> {
        if num == 0 || den == 0 {
            return None;
        }
        let g = gcd(num, den);
        Some(Ratio {
            num: u32::try_from(num / g).ok()?,
            den: u32::try_from(den / g).ok()?,
        })
    }
}

impl Ratio {
    /// Rapport d'affichage d'une image `width` × `height` d'échantillons de rapport `sar` :
    /// SAR × largeur / hauteur, réduit.
    #[must_use]
    pub fn display(sar: Ratio, width: u32, height: u32) -> Option<Ratio> {
        Ratio::reduced(
            u64::from(sar.num) * u64::from(width),
            u64::from(sar.den) * u64::from(height),
        )
    }
}

/// Rapport exact à termes larges : cadence, ou durée d'un tick. Comparer deux rapports réduits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rational {
    pub num: u64,
    pub den: u64,
}

impl Rational {
    /// `num/den` réduit ; `None` si un terme est nul.
    #[must_use]
    pub fn reduced(num: u64, den: u64) -> Option<Rational> {
        if num == 0 || den == 0 {
            return None;
        }
        let g = gcd(num, den);
        Some(Rational {
            num: num / g,
            den: den / g,
        })
    }
}

impl From<Ratio> for Rational {
    fn from(r: Ratio) -> Rational {
        Rational {
            num: r.num.into(),
            den: r.den.into(),
        }
    }
}

/// Plus grand diviseur commun de deux termes non nuls.
fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Balayage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scan {
    Progressive,
    Interlaced,
    Unknown,
}

/// Format de chrominance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chroma {
    Monochrome,
    C420,
    C422,
    C444,
}

impl Chroma {
    /// `chroma_format_idc` de H.264 et HEVC (table 6-1) ; 4:2:0 au-delà de 3 (valeur fautive,
    /// signalée à la lecture du SPS).
    #[must_use]
    pub fn from_format_idc(idc: u8) -> Chroma {
        match idc {
            0 => Chroma::Monochrome,
            2 => Chroma::C422,
            3 => Chroma::C444,
            _ => Chroma::C420,
        }
    }
}

/// Données de séquence (DATA.SEQ.01), tirées des jeux de paramètres actifs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeqInfo {
    pub codec: Codec,
    pub profile: Interp,
    /// `None` en MPEG-1.
    pub level: Option<Interp>,
    /// HEVC.
    pub tier: Option<Interp>,
    /// Rognage appliqué.
    pub width: u32,
    pub height: u32,
    /// Taille codée (macroblocs ou échantillons de luminance), avant rognage.
    pub coded_width: u32,
    pub coded_height: u32,
    /// Images par seconde.
    pub frame_rate: Option<Ratio>,
    pub scan: Scan,
    pub sar: Option<Ratio>,
    pub dar: Option<Ratio>,
    pub chroma: Chroma,
    pub bit_depth_luma: u8,
    pub bit_depth_chroma: u8,
    /// HEVC : taille d'un CTB en échantillons de luminance.
    pub ctb_size: Option<u16>,
}

/// Structure d'une entrée d'index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PicStructure {
    Frame,
    TopField,
    BottomField,
    /// Entrée faite de deux champs (deux AU).
    FieldPair,
    /// Image H.264 à trames et champs adaptatifs par macrobloc.
    Mbaff,
}

/// Données de l'image (DATA.PIC.01), tirées de la syntaxe de l'entrée d'index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PicInfo {
    /// Type de la 1re tranche (P si inconnu ; HEVC : I pour une IRAP dont la tranche n'est pas
    /// lue), comme l'index.
    pub picture: PictureType,
    /// H.264 et HEVC : type de NAL de la 1re tranche.
    pub nal_unit_type: Option<u8>,
    pub nal_unit_name: Option<&'static str>,
    /// MPEG-2.
    pub temporal_reference: Option<u16>,
    pub structure: PicStructure,
    pub scan: Scan,
    /// Unités de tranche (H.264 : NAL 1 et 5 ; HEVC : segments de tranche ; MPEG-2 : tranches),
    /// des deux champs d'une paire.
    pub slices: u32,
    /// HEVC ; 1 sans tiles.
    pub tiles: Option<u32>,
    /// Jeux de paramètres présents dans l'entrée, dans l'ordre de [`ParamKind::code`].
    pub params: Vec<ParamKind>,
    /// Au moins une unité SEI dans l'entrée (H.264 : NAL 6 ; HEVC : NAL 39 et 40), comme le
    /// `ParamSet::SEI` de l'index (vignettes).
    pub sei: bool,
    pub timecode: Option<Timecode>,
    /// `active_format` (AFD) de la 1re donnée utilisateur « DTG1 » qui en porte un.
    pub afd: Option<u8>,
}

/// Blocs (macroblocs ou CTB) au plus dans une grille dont les tranches sont détaillées en
/// suites de blocs : au-delà (taille d'image fautive), les tranches n'ont que leur adresse, et la
/// mémoire d'une grille reste bornée. Une image 8K en CTB de 16 en compte 130 560.
pub const MAX_GRID_BLOCKS: u64 = 1 << 21;

/// Suite de blocs d'une même ligne : colonnes `x0..x1` de la ligne `y`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockRun {
    pub y: u32,
    pub x0: u32,
    pub x1: u32,
}

impl BlockRun {
    /// Blocs de la suite.
    #[must_use]
    pub fn len(self) -> u32 {
        self.x1.saturating_sub(self.x0)
    }

    /// Suite vide.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// Suites du balayage ligne par ligne des adresses `start..end` d'une grille large de
    /// `width` blocs.
    #[must_use]
    pub fn raster(start: u32, end: u32, width: u32) -> Vec<BlockRun> {
        let mut runs = Vec::new();
        if width == 0 {
            return runs;
        }
        let mut a = start;
        while a < end {
            let (y, x0) = (a / width, a % width);
            let x1 = width.min(x0.saturating_add(end - a));
            runs.push(BlockRun { y, x0, x1 });
            a += x1 - x0;
        }
        runs
    }
}

/// Forme des tranches d'une grille.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliceShape {
    /// `runs` couvre la tranche.
    Runs,
    /// H.264 FMO : forme non calculée (D11).
    Fmo,
    /// MPEG-2 : lignes connues, abscisse de début inconnue.
    Rows,
}

/// Tranche d'une image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceArea {
    /// Rang dans l'ordre des adresses : S0, S1…
    pub index: u32,
    /// Adresse du 1er bloc, telle que lue (H.264 : `first_mb_in_slice` × (1 + MBAFF) ; HEVC :
    /// `slice_segment_address`, en balayage raster ; MPEG-2 : 1er bloc de la ligne).
    pub first_block: u32,
    pub picture: PictureType,
    /// HEVC : nombre de segments dépendants rattachés.
    pub dependent_segments: u32,
    /// H.264 FMO : groupe de la tranche ; `None`, il n'est pas calculé sans la carte des groupes
    /// (§8.2.2, F11).
    pub slice_group: Option<u8>,
    pub runs: Vec<BlockRun>,
}

impl SliceArea {
    /// Blocs couverts par `runs`.
    #[must_use]
    pub fn blocks(&self) -> u64 {
        self.runs.iter().map(|r| u64::from(r.len())).sum()
    }
}

/// Grille des tranches d'une image codée (image ou champ).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceGrid {
    /// 16, ou la taille du CTB.
    pub block: u16,
    pub width_blocks: u32,
    pub height_blocks: u32,
    /// Champ : les lignes de blocs sont celles de ce champ (hauteur en pixels × 2, lignes d'une
    /// parité).
    pub structure: PicStructure,
    pub shape: SliceShape,
    pub slices: Vec<SliceArea>,
}

/// Rectangle `w` × `h` en `(x, y)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Intervalle `[a, a + n)` borné à `[0, limit)` : (début, longueur).
fn clip(a: u64, n: u64, limit: u32) -> (u32, u32) {
    let limit = u64::from(limit);
    let start = a.min(limit);
    let end = a.saturating_add(n).min(limit);
    // Bornés par `limit`, qui tient sur 32 bits.
    (
        u32::try_from(start).unwrap_or(u32::MAX),
        u32::try_from(end - start).unwrap_or(u32::MAX),
    )
}

impl PixelRect {
    /// Rectangle des intervalles `(x, w)` et `(y, h)`.
    fn spans((x, w): (u32, u32), (y, h): (u32, u32)) -> PixelRect {
        PixelRect { x, y, w, h }
    }
}

impl SliceGrid {
    /// Rectangle en pixels de l'image décodée d'une suite de blocs, borné à `(width, height)`.
    /// Champ : une ligne de blocs couvre `2 × block` lignes de l'image (celles de sa parité).
    #[must_use]
    pub fn pixels(&self, run: BlockRun, width: u32, height: u32) -> PixelRect {
        let block = u64::from(self.block);
        let lines = match self.structure {
            PicStructure::TopField | PicStructure::BottomField => 2 * block,
            _ => block,
        };
        PixelRect::spans(
            clip(
                u64::from(run.x0) * block,
                u64::from(run.len()) * block,
                width,
            ),
            clip(u64::from(run.y) * lines, lines, height),
        )
    }
}

/// Découpage d'une image HEVC en tiles (H.265 §6.5.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileGrid {
    pub ctb: u16,
    /// Bornes en CTB, de 0 à la largeur : `columns + 1` valeurs.
    pub col_bd: Vec<u32>,
    pub row_bd: Vec<u32>,
    /// Taille de l'image décodée, avant rognage.
    pub width: u32,
    pub height: u32,
}

impl TileGrid {
    /// Tiles de l'image.
    #[must_use]
    pub fn count(&self) -> u32 {
        let cols = u32::try_from(self.col_bd.len().saturating_sub(1)).unwrap_or(u32::MAX);
        let rows = u32::try_from(self.row_bd.len().saturating_sub(1)).unwrap_or(u32::MAX);
        cols.saturating_mul(rows)
    }

    /// Tile `i` (T0, T1… en ordre de balayage) : rectangle en CTB (x, y, w, h) et en pixels,
    /// borné à l'image.
    #[must_use]
    pub fn tile(&self, index: u32) -> Option<(PixelRect, PixelRect)> {
        if index >= self.count() {
            return None;
        }
        let columns = self.col_bd.len() - 1;
        let index = usize::try_from(index).ok()?;
        let span = |bd: &[u32], k: usize| (bd[k], bd[k + 1].saturating_sub(bd[k]));
        let ctb_cols = span(&self.col_bd, index % columns);
        let ctb_rows = span(&self.row_bd, index / columns);
        let size = u64::from(self.ctb);
        let pixels = |(start, len): (u32, u32), limit| {
            clip(u64::from(start) * size, u64::from(len) * size, limit)
        };
        Some((
            PixelRect::spans(ctb_cols, ctb_rows),
            PixelRect::spans(pixels(ctb_cols, self.width), pixels(ctb_rows, self.height)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn param_kind_codes_roundtrip() {
        let all = [
            ParamKind::Vps,
            ParamKind::Sps,
            ParamKind::Pps,
            ParamKind::Mpeg2Sequence,
            ParamKind::Mpeg2Gop,
        ];
        for (i, k) in all.into_iter().enumerate() {
            assert_eq!(usize::from(k.code()), i);
            assert_eq!(ParamKind::from_code(k.code()), Some(k));
        }
        assert_eq!(ParamKind::from_code(5), None);
    }

    #[test]
    fn ratio_is_reduced() {
        assert_eq!(Ratio::reduced(1920, 1080), Some(Ratio { num: 16, den: 9 }));
        assert_eq!(Ratio::reduced(50, 1), Some(Ratio { num: 50, den: 1 }));
        assert_eq!(Ratio::reduced(0, 1), None);
        assert_eq!(Ratio::reduced(1, 0), None);
        let wide = Rational::reduced(u64::MAX - 1, 2).unwrap();
        assert_eq!((wide.num, wide.den), (u64::MAX / 2, 1));
        assert_eq!(Rational::reduced(0, 1), None);
        assert_eq!(Rational::reduced(1, 0), None);
        let film = Ratio::reduced(48_000, 2002).unwrap();
        assert_eq!(
            Rational::from(film),
            Rational {
                num: 24_000,
                den: 1001
            }
        );
        assert_eq!(Ratio::reduced(u64::MAX, 1), None);
        let square = Ratio { num: 1, den: 1 };
        assert_eq!(
            Ratio::display(square, 720, 576),
            Some(Ratio { num: 5, den: 4 })
        );
        assert_eq!(Ratio::display(square, 0, 576), None);
    }

    #[test]
    fn raster_runs_cut_at_line_ends() {
        let r = |y, x0, x1| BlockRun { y, x0, x1 };
        assert_eq!(
            BlockRun::raster(78, 243, 80),
            [r(0, 78, 80), r(1, 0, 80), r(2, 0, 80), r(3, 0, 3)]
        );
        assert_eq!(BlockRun::raster(5, 5, 80), []);
        assert_eq!(BlockRun::raster(0, 9, 0), []);
        assert!(r(0, 4, 4).is_empty());
        assert_eq!(r(2, 3, 7).len(), 4);
    }

    #[test]
    fn pixels_of_runs_and_tiles_are_clipped() {
        let mut g = SliceGrid {
            block: 16,
            width_blocks: 45,
            height_blocks: 36,
            structure: PicStructure::Frame,
            shape: SliceShape::Runs,
            slices: Vec::new(),
        };
        let run = BlockRun {
            y: 35,
            x0: 40,
            x1: 45,
        };
        assert_eq!(
            g.pixels(run, 710, 570),
            PixelRect {
                x: 640,
                y: 560,
                w: 70,
                h: 10
            }
        );
        g.structure = PicStructure::BottomField;
        let run = BlockRun {
            y: 1,
            x0: 0,
            x1: 45,
        };
        assert_eq!(
            g.pixels(run, 720, 576),
            PixelRect {
                x: 0,
                y: 32,
                w: 720,
                h: 32
            }
        );
        let t = TileGrid {
            ctb: 64,
            col_bd: vec![0, 10, 15, 30],
            row_bd: vec![0, 6, 17],
            width: 1920,
            height: 1080,
        };
        assert_eq!(t.count(), 6);
        let (c, p) = t.tile(5).unwrap();
        assert_eq!(
            c,
            PixelRect {
                x: 15,
                y: 6,
                w: 15,
                h: 11
            }
        );
        assert_eq!(
            p,
            PixelRect {
                x: 960,
                y: 384,
                w: 960,
                h: 696
            }
        );
        assert_eq!(t.tile(6), None);
        let none = TileGrid {
            col_bd: vec![],
            ..t
        };
        assert_eq!((none.count(), none.tile(0)), (0, None));
    }

    #[test]
    fn chroma_of_format_idc() {
        let all = [0, 1, 2, 3, 7].map(Chroma::from_format_idc);
        assert_eq!(
            all,
            [
                Chroma::Monochrome,
                Chroma::C420,
                Chroma::C422,
                Chroma::C444,
                Chroma::C420
            ]
        );
    }
}
