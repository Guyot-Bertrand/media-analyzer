//! Syntaxe vidéo MPEG-2 (ISO/CEI 13818-2 | Rec. UIT-T H.262) et MPEG-1 (ISO/CEI 11172-2) :
//! en-tête de séquence et ses extensions (séquence, affichage, matrices de quantification),
//! GOP, en-tête d'image et extension de codage d'image, tranche (jusqu'aux données de
//! macroblocs), données utilisateur (AFD « DTG1 », sous-titres « GA94 »), fin de séquence.
//!
//! Un seul code de lecture par élément de syntaxe, générique sur l'enregistreur : `Fast` à
//! l'indexation, `TreeRecorder` pour l'arbre. Les règles violées sont relevées par champ
//! ([`rules`]) ; les noms d'éléments sont ceux de la norme. MPEG-2 n'a ni octets d'émulation
//! ni Exp-Golomb : l'unité est lue telle quelle.
//!
//! **Unité** : les octets qui suivent `00 00 01`, octet de code compris, jusqu'au code suivant ;
//! elle garde ses zéros de fin (bourrage ou bits significatifs nuls), sauf les deux qui
//! appartiennent au `00 00 01` suivant (F1). La dernière unité d'un flux va jusqu'à la fin des
//! données, zéros compris, comme chez `trace_headers`.
//!
//! **Arbre** : un groupe racine au nom de la norme (`sequence_header`, `sequence_extension`,
//! `sequence_display_extension`, `quant_matrix_extension`, `picture_coding_extension`,
//! `group_of_pictures_header`, `picture_header`, `user_data`, `slice`, `sequence_end`…), dont la
//! 1re feuille est l'octet de code en position 0 (`sequence_header_code`,
//! `extension_start_code`, `group_start_code`, `picture_start_code`, `user_data_start_code`,
//! `slice_vertical_position` pour une tranche, `sequence_end_code`). Les unités d'en-tête
//! finissent par une feuille opaque `next_start_code` (alignement et bourrage) s'il reste des
//! bits ; une tranche finit par la feuille opaque `macroblock_data`, des données utilisateur par
//! `user_data`, une extension non détaillée par `extension_data`. La somme des longueurs des
//! feuilles égale donc toujours la taille de l'unité.
//!
//! **Contexte** : la séquence en vigueur (en-tête et extensions, remplacée par tout en-tête lu,
//! même en erreur), la structure de la dernière image, et la place où une extension est
//! admise (§6.2.2.2). Sans `sequence_extension` après l'en-tête de séquence, le flux est du
//! MPEG-1 ([`Sequence::mpeg1`]) : les en-têtes communs sont lus de même.

mod grid;
mod info;
mod labels;
mod picture;
pub mod rules;
mod sequence;
mod slice;

#[cfg(test)]
mod tests;

use ma_bits::{BitError, End, Faults, Recorder, Syntax};
use ma_core::{MsgDef, Timecode};

pub use grid::slice_grid;
pub use info::{facts, seq_info};

use ma_bits::{sat8, sat16, sat32};

/// Sous-famille des messages de syntaxe MPEG-2 (D5).
pub const SUB_FAMILY: &str = "mpeg2";

/// Séquence en vigueur : `sequence_header` (§6.2.2.1) et extensions de séquence qui le suivent
/// (§6.2.2.3, §6.2.2.4). Tailles et débit extensions comprises.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sequence {
    /// `horizontal_size_extension` << 12 | `horizontal_size_value`.
    pub horizontal_size: u32,
    /// `vertical_size_extension` << 12 | `vertical_size_value`.
    pub vertical_size: u32,
    pub aspect_ratio_information: u8,
    pub frame_rate_code: u8,
    /// `frame_rate_extension_n`, `frame_rate_extension_d`.
    pub frame_rate_ext: (u8, u8),
    /// `bit_rate_extension` << 18 | `bit_rate_value` (unités de 400 bit/s).
    pub bit_rate: u32,
    /// Taille du tampon VBV en bits : (`vbv_buffer_size_extension` << 10 |
    /// `vbv_buffer_size_value`) × 16 384 (§6.3.3) ; au plus 2^32 − 2^14.
    pub vbv_buffer_size: u32,
    pub profile_and_level: Option<u8>,
    pub progressive_sequence: Option<bool>,
    pub chroma_format: Option<u8>,
    /// `low_delay` (`sequence_extension`).
    pub low_delay: Option<bool>,
    /// `display_horizontal_size`, `display_vertical_size` (`sequence_display_extension`).
    pub display_size: Option<(u16, u16)>,
    /// `video_format` (`sequence_display_extension`, table 6-6).
    pub video_format: Option<u8>,
    /// `colour_primaries` (`sequence_display_extension`, si `colour_description`).
    pub colour_primaries: Option<u8>,
    /// `transfer_characteristics` (`sequence_display_extension`, si `colour_description`).
    pub transfer_characteristics: Option<u8>,
    /// `matrix_coefficients` (`sequence_display_extension`, si `colour_description`). MPEG-2 n'a
    /// pas d'indicateur de plage : toujours limitée.
    pub matrix_coefficients: Option<u8>,
    /// Aucune `sequence_extension` reçue depuis le `sequence_header`.
    pub mpeg1: bool,
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Rapport `n:d` réduit ; `None` si l'un est nul ou si le résultat dépasse `u32`.
fn reduce(n: u64, d: u64) -> Option<(u32, u32)> {
    if n == 0 || d == 0 {
        return None;
    }
    let g = gcd(n, d);
    Some((u32::try_from(n / g).ok()?, u32::try_from(d / g).ok()?))
}

impl Sequence {
    /// Fréquence d'images : `frame_rate_value` × (`frame_rate_extension_n` + 1) /
    /// (`frame_rate_extension_d` + 1) (§6.3.5), réduite ; `None` pour un code réservé.
    #[must_use]
    pub fn frame_rate(&self) -> Option<(u32, u32)> {
        let (n, d) = labels::frame_rate(self.frame_rate_code)?;
        let (en, ed) = self.frame_rate_ext;
        reduce(
            u64::from(n) * (u64::from(en) + 1),
            u64::from(d) * (u64::from(ed) + 1),
        )
    }

    /// Rectangle d'affichage : `sequence_display_extension` s'il y en a une, sinon la taille
    /// codée.
    fn display(&self) -> (u64, u64) {
        match self.display_size {
            Some((w, h)) => (u64::from(w), u64::from(h)),
            None => (
                u64::from(self.horizontal_size),
                u64::from(self.vertical_size),
            ),
        }
    }

    /// Rapport d'affichage (DAR, §6.3.3, F18) : donné par les codes 2 à 4 ; pour le code 1
    /// (échantillons carrés), celui du rectangle d'affichage. MPEG-1 : seulement pour le code 1.
    #[must_use]
    pub fn dar(&self) -> Option<(u32, u32)> {
        match self.aspect_ratio_information {
            1 => {
                let (w, h) = self.display();
                reduce(w, h)
            }
            2..=4 if !self.mpeg1 => labels::aspect_ratio(self.aspect_ratio_information),
            _ => None,
        }
    }

    /// Rapport d'échantillon (SAR, §6.3.3, F18) : 1:1 pour le code 1 ; pour les codes 2 à 4,
    /// DAR × hauteur / largeur du rectangle d'affichage. MPEG-1 : seulement pour le code 1.
    #[must_use]
    pub fn sar(&self) -> Option<(u32, u32)> {
        match self.aspect_ratio_information {
            1 => Some((1, 1)),
            2..=4 if !self.mpeg1 => {
                let (n, d) = labels::aspect_ratio(self.aspect_ratio_information)?;
                let (w, h) = self.display();
                reduce(u64::from(n) * h, u64::from(d) * w)
            }
            _ => None,
        }
    }
}

/// Contenu reconnu d'une unité.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    SequenceHeader,
    SequenceExtension,
    SequenceDisplayExtension,
    QuantMatrixExtension,
    PictureCodingExtension {
        picture_structure: u8,
        top_field_first: bool,
        repeat_first_field: bool,
        progressive_frame: bool,
    },
    /// Extension listée sans être détaillée (échelonnabilité, droits d'auteur, affichage
    /// d'image, réservées…).
    OtherExtension {
        id: u8,
    },
    Gop {
        timecode: Timecode,
        closed_gop: bool,
        broken_link: bool,
    },
    Picture {
        temporal_reference: u16,
        picture_coding_type: u8,
        /// `vbv_delay`, en 90 kHz (0xFFFF : aucun délai donné) ; `None` : coupé avant.
        vbv_delay: Option<u16>,
    },
    UserData {
        /// `active_format` d'un `afd_data` (« DTG1 »).
        afd: Option<u8>,
        /// « GA94 » 0x03 avec `cc_data` utile.
        captions: bool,
    },
    /// `slice_vertical_position` (extension comprise : `(ext << 7) + position`) ;
    /// `quantiser_scale_code` vaut 0 s'il n'a pas été lu (tranche sans séquence).
    Slice {
        vertical_position: u16,
        quantiser_scale_code: u8,
    },
    SequenceEnd,
    /// Code réservé, `sequence_error_code`, code système, ou unité vide.
    Other,
}

/// Résultat de la lecture d'une unité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    /// Octet de code (0 pour une unité vide).
    pub code: u8,
    pub unit: Unit,
    pub faults: Faults,
    pub end: End,
}

/// Place où une extension est attendue (§6.2.2.2 et §6.2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Place {
    /// Début du flux ou après `sequence_end_code` : aucun contrôle.
    #[default]
    Unknown,
    /// Juste après `sequence_header` : `sequence_extension`.
    AfterSeqHeader,
    /// Après `sequence_extension` : extensions de séquence (affichage, échelonnabilité).
    SeqExt,
    /// Après `group_of_pictures_header` : aucune extension.
    Gop,
    /// Juste après `picture_header` : `picture_coding_extension`.
    AfterPicHeader,
    /// Après `picture_coding_extension` : extensions d'image.
    PicExt,
    /// Après une tranche : aucune extension.
    Slices,
}

/// Champs de `sequence_header` comparés d'un en-tête au suivant (§6.1.1.6), avec leur
/// position : tailles, rapport, fréquence, débit, VBV, `constrained_parameters_flag`.
type Baseline = [(u64, u32); 7];

/// Ce que la lecture garde d'une unité à l'autre, à taille fixe.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Context {
    seq: Option<Sequence>,
    /// Dernier en-tête de séquence lu jusqu'à `constrained_parameters_flag`, depuis le dernier
    /// `sequence_end_code`.
    baseline: Option<Baseline>,
    /// `sequence_scalable_extension` en mode de partition des données : la tranche porte
    /// `priority_breakpoint`.
    data_partitioning: bool,
    /// La dernière image est un champ (`picture_structure` 1 ou 2) : moitié moins de lignes
    /// de macroblocs.
    field_picture: bool,
    place: Place,
}

impl Context {
    #[must_use]
    pub fn new() -> Context {
        Self::default()
    }

    /// Séquence en vigueur.
    #[must_use]
    pub fn sequence(&self) -> Option<&Sequence> {
        self.seq.as_ref()
    }

    /// Lit une unité : l'octet de code de début, puis sa charge. `whole = false` : `unit` n'est
    /// que le début de l'unité (la fin des données n'est pas une faute, `End::Cut`).
    pub fn parse<R: Recorder>(&mut self, unit: &[u8], whole: bool, rec: &mut R) -> Parsed {
        let mut s = if whole {
            Syntax::new(unit, rec)
        } else {
            Syntax::partial(unit, rec)
        };
        let code = unit.first().copied().unwrap_or(0);
        let mut out = Unit::Other;
        let r = if unit.is_empty() {
            s.group("unit", |s| s.u("start_code", 8).map(|_| ()))
        } else {
            self.dispatch(&mut s, unit, code, &mut out)
        };
        let end = match r {
            Ok(()) => End::Complete,
            Err(BitError::Truncated { .. }) if whole => End::Truncated,
            Err(BitError::Truncated { .. }) => End::Cut,
            Err(_) => End::Unreadable,
        };
        Parsed {
            code,
            unit: out,
            faults: s.faults,
            end,
        }
    }

    fn dispatch<R: Recorder>(
        &mut self,
        s: &mut Syntax<'_, '_, R>,
        unit: &[u8],
        code: u8,
        out: &mut Unit,
    ) -> Result<(), BitError> {
        match code {
            0x00 => picture::picture_header(self, s, out),
            0x01..=0xAF => slice::read(self, s, out),
            0xB2 => picture::user_data(s, out),
            0xB3 => sequence::sequence_header(self, s, out),
            0xB5 => {
                let id = unit.get(1).map(|b| b >> 4);
                sequence::extension(self, s, id, out)
            }
            0xB7 => sequence::sequence_end(self, s, out),
            0xB8 => picture::gop(self, s, out),
            _ => other(s, code),
        }
    }
}

/// Feuille opaque `next_start_code` : alignement et bourrage jusqu'à la fin de l'unité.
fn tail<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<(), BitError> {
    let n = s.bits.bits_left();
    if n > 0 {
        s.opaque("next_start_code", n)?;
    }
    Ok(())
}

/// Unité listée sans être lue : code réservé (B0, B1, B6), `sequence_error_code` (B4), code
/// système (B9 à FF).
fn other<R: Recorder>(s: &mut Syntax<'_, '_, R>, code: u8) -> Result<(), BitError> {
    let (group, field) = match code {
        0xB4 => ("sequence_error", "sequence_error_code"),
        0xB9..=0xFF => ("system_unit", "system_start_code"),
        _ => ("reserved_unit", "reserved_start_code"),
    };
    s.group(group, |s| {
        s.u(field, 8)?;
        let n = s.bits.bits_left();
        if n > 0 {
            s.opaque("unit_data", n)?;
        }
        Ok(())
    })
}

/// Messages de la crate : règles puis interprétations propres (vérifiés contre
/// `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    rules::MARKER_BIT.def,
    rules::SEQ_SIZE.def,
    rules::ASPECT_RATIO.def,
    rules::FRAME_RATE.def,
    rules::PROFILE_LEVEL.def,
    rules::CHROMA_FORMAT.def,
    rules::EXTENSION_ID.def,
    rules::EXTENSION_PLACE.def,
    rules::PICTURE_TYPE.def,
    rules::F_CODE.def,
    rules::PICTURE_STRUCTURE.def,
    rules::QUANTISER_SCALE.def,
    rules::SLICE_POSITION.def,
    rules::TIME_CODE.def,
    rules::SEQ_CHANGED.def,
    labels::TOP_FIELD,
    labels::BOTTOM_FIELD,
    labels::FRAME_PICTURE,
    labels::VBV_DELAY_NONE,
];
