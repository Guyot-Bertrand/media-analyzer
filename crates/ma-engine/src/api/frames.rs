//! Images d'une piste vidéo et navigation : fenêtre d'images des vignettes, cibles des six
//! boutons (NAV.BTN.01), modes toutes / RAP / I (NAV.MODE.01).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Images que montrent les vignettes et que parcourent « précédente » et « suivante ».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NavMode {
    /// Toutes les images.
    All,
    /// Points d'accès aléatoire seulement (NAV.MODE.01) : toute image où le décodeur peut
    /// démarrer, soit IDR, CRA, BLA (dont une I MPEG-2 à `broken_link`), point de reprise H.264 ou
    /// HEVC (toute image I, P ou B portant un SEI « recovery point », y compris le rafraîchissement
    /// progressif) et, en MPEG-2, toute image I, GOP ouvert ou fermé. Les images de la fenêtre de
    /// reprise d'un tel point se décodent depuis le RAP précédent ; liaison rompue : non décodables.
    /// Un point HEVC approché (`exact_match_flag` à 0) est listé, mais aucun décodage n'en part.
    Rap,
    /// Images I seulement.
    Intra,
}

/// Bouton de navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NavAction {
    First,
    PrevIntra,
    Prev,
    Next,
    NextIntra,
    Last,
}

/// Cible d'un bouton, ou d'« aller à l'image N ».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NavTarget {
    /// Image de présentation `pres_idx`.
    Frame { pres_idx: u32 },
    /// Action impossible depuis cette image.
    None,
    /// Recherche arrêtée à `MAX_NAV_SCAN` images, ou partie non indexée. Un index arrêté avant
    /// la fin (tâche annulée, échec) n'est jamais complet : au-delà de sa partie publiée, la
    /// réponse reste `Unknown`.
    Unknown,
}

/// Cibles des six boutons depuis l'image `pres_idx` (ordre de présentation) de la piste `video`,
/// dans le mode `mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct NavTargets {
    pub video: u32,
    pub pres_idx: u32,
    pub mode: NavMode,
    /// Première image décodable.
    pub first: NavTarget,
    /// Image I précédente, quel que soit le mode.
    pub prev_intra: NavTarget,
    /// Image précédente du mode.
    pub prev: NavTarget,
    /// Image suivante du mode.
    pub next: NavTarget,
    /// Image I suivante, quel que soit le mode.
    pub next_intra: NavTarget,
    /// Dernière image décodable de la partie publiée.
    pub last: NavTarget,
}

/// Cible d'« aller à l'image `pres_idx` » (ordre de présentation) de la piste `video`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct GotoFrame {
    pub video: u32,
    pub pres_idx: u32,
    pub target: NavTarget,
}

impl NavTargets {
    /// Cible du bouton `action`.
    #[must_use]
    pub fn target(&self, action: NavAction) -> NavTarget {
        match action {
            NavAction::First => self.first,
            NavAction::PrevIntra => self.prev_intra,
            NavAction::Prev => self.prev,
            NavAction::Next => self.next,
            NavAction::NextIntra => self.next_intra,
            NavAction::Last => self.last,
        }
    }
}

/// Type d'image ; écrit en capitales (`"I"`), exception à la règle des énumérations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "UPPERCASE")]
pub enum PictureKind {
    I,
    P,
    B,
    /// Type jamais lu : le début de l'image est perdu.
    Unknown,
}

/// Point d'accès aléatoire d'une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RapName {
    /// Pas un point d'accès aléatoire.
    None,
    Idr,
    Cra,
    Bla,
    /// Point de reprise (SEI « recovery point » H.264 ou HEVC). L'étendue de reprise n'est pas rendue :
    /// elle se compte en présentation pour un TS, en décodage pour un ES brut.
    Recovery,
    /// Image I (MPEG-2) ; un RAP seulement si son GOP est fermé.
    Intra {
        closed_gop: bool,
    },
}

/// Image de tête : elle précède son RAP en présentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LeadingName {
    None,
    /// RASL ou équivalent : dépend du RAP précédent.
    Skippable,
    /// RADL : décodable seule.
    Decodable,
}

/// Unité de paramètres ou d'en-tête portée par une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ParamSetName {
    Vps,
    Sps,
    Pps,
    Sei,
    /// Délimiteur d'AU.
    Aud,
    /// MPEG-2 : `sequence_header`.
    SeqHeader,
    /// MPEG-2 : `sequence_extension`.
    SeqExt,
    /// MPEG-2 : `group_of_pictures_header`.
    GopHeader,
}

/// Image d'une fenêtre (vignette).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FrameItem {
    pub pres_idx: u32,
    pub decode_idx: u32,
    pub picture: PictureKind,
    pub rap: RapName,
    pub leading: LeadingName,
    pub param_sets: Vec<ParamSetName>,
    /// Octet du fichier (TS : paquet du début du PES ; ES brut : début de l'entrée).
    #[ts(type = "number")]
    pub offset: u64,
    /// Numéro du paquet à `offset` (TS) ; `None` sans paquets (ES brut).
    #[ts(type = "number | null")]
    pub packet: Option<u64>,
    /// PTS du flux, 90 kHz.
    #[ts(type = "number | null")]
    pub pts: Option<i64>,
    /// DTS du flux ; `None` pour un PTS estimé ou sans horodatage.
    #[ts(type = "number | null")]
    pub dts: Option<i64>,
    pub pts_estimated: bool,
    /// Octets d'ES de l'image.
    pub size: u32,
    /// Des octets de l'image ont été perdus (TS).
    pub damaged: bool,
    /// 1, ou 2 pour une paire de champs.
    pub fields: u8,
    /// L'image peut être décodée (elle suit le premier RAP et n'en dépend pas d'un absent).
    pub decodable: bool,
}

/// Images du mode `mode` de la piste `video`, en ordre de présentation croissant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FramesWindow {
    pub video: u32,
    pub mode: NavMode,
    /// Images publiées de la piste.
    pub published: u32,
    pub items: Vec<FrameItem>,
}
