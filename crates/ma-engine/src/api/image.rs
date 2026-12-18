//! Image décodée et vignettes (SET.VIDEO.01, D14, D15) : demande par ticket, descripteur en JSON,
//! pixels hors JSON ([`FramePixels`]), mode de décodage et replis notifiés.

use std::sync::Arc;

use ma_decode::DecodedFrame;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{ApiError, MsgRef};

/// Ticket d'une demande d'image (vue ou vignette) : compteur du moteur, jamais réutilisé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
pub struct FrameTicket(#[ts(type = "number")] pub u64);

/// Tickets des vignettes demandées (`Engine::request_thumbnails`), un par entrée de `pres_idx`, dans
/// l'ordre de la demande.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Thumbnails {
    pub tickets: Vec<FrameTicket>,
}

/// Rectangle en pixels de l'image d'affichage, origine en haut à gauche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ViewRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Demande d'une image de la vue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FrameRequest {
    pub video: u32,
    pub pres_idx: u32,
    /// Partie de l'image à rendre. `None` : toute l'image.
    pub region: Option<ViewRect>,
    /// Taille de sortie en pixels.
    pub out_width: u32,
    pub out_height: u32,
}

/// Disposition des plans d'une image rendue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PixelLayoutName {
    /// Y, Cb, Cr sur 8 bits.
    Planar8,
    /// Y, Cb, Cr sur 16 bits petit-boutistes, 10 bits de poids faible.
    Planar10,
    /// NV12 : Y, puis Cb et Cr entrelacés, sur 8 bits.
    SemiPlanar8,
    /// P010 : comme NV12 sur 16 bits petit-boutistes, 10 bits de poids fort.
    SemiPlanar10,
}

/// Matrice `Y'CbCr` → `R'G'B'` à appliquer à une image rendue : déclarée par le flux, sinon BT.601
/// jusqu'à 576 lignes et BT.709 au-delà (matrice non précisée, ou autre).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ColorMatrixName {
    /// UIT-R BT.601 (Kr 0,299, Kb 0,114).
    Bt601,
    /// UIT-R BT.709 (Kr 0,2126, Kb 0,0722).
    Bt709,
    /// UIT-R BT.2020, luminance non constante (Kr 0,2627, Kb 0,0593).
    #[serde(rename = "bt2020_ncl")]
    Bt2020Ncl,
}

/// Mode de décodage effectif.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DecodeModeName {
    /// Aucune image encore décodée (service d'images pas encore démarré, ou matériel attaché pas
    /// encore confirmé).
    Unknown,
    Hardware,
    Software,
    /// Aucun décodeur : son ouverture a été refusée (codec ou profil non pris en charge, échec
    /// du décodeur), aucune image ne peut être rendue pour la piste.
    Unavailable,
}

/// Plan d'une image rendue, dans la suite des plans mis bout à bout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PlaneDesc {
    /// Largeur en échantillons ; plan Cb/Cr entrelacé (NV12, P010) : en couples Cb/Cr.
    pub width: u32,
    pub height: u32,
    /// Octets par ligne (au moins `2 × width` en 16 bits, `4 × width` pour un couple 16 bits).
    pub stride: u32,
    /// Position du plan dans la suite des plans mis bout à bout.
    #[ts(type = "number")]
    pub offset: u64,
    #[ts(type = "number")]
    pub len: u64,
}

/// Description d'une image rendue (ses octets : `Engine::frame_pixels`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FrameDescriptor {
    pub ticket: FrameTicket,
    pub video: u32,
    pub pres_idx: u32,
    pub decode_idx: u32,
    /// Taille d'affichage de l'image décodée.
    pub full_width: u32,
    pub full_height: u32,
    /// Région réellement rendue (bornée à l'image, alignée sur le pair).
    pub region: ViewRect,
    pub out_width: u32,
    pub out_height: u32,
    pub layout: PixelLayoutName,
    pub planes: Vec<PlaneDesc>,
    /// Somme des `len` des plans.
    #[ts(type = "number")]
    pub byte_len: u64,
    /// Image décodée malgré une erreur du flux (AU corrompue, référence absente).
    pub corrupt: bool,
    /// Mode du décodeur qui l'a rendue.
    pub mode: DecodeModeName,
    /// Matrice de couleur de l'image (lue sur chaque image : suit un changement de séquence).
    pub matrix: ColorMatrixName,
    /// Plage pleine ; sinon limitée (plage non précisée : limitée).
    pub full_range: bool,
}

/// Issue d'une demande d'image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FrameOutcome {
    Ready {
        descriptor: FrameDescriptor,
    },
    /// `Cancelled` : demande remplacée (vue) ou hors du nouvel ensemble (vignettes).
    Failed {
        error: ApiError,
    },
}

/// Événement notable du décodage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DecodeNotice {
    /// Le décodeur matériel a échoué : repli logiciel (une fois par service d'images).
    /// `reason` : `decode-fallback`, dont le paramètre `detail` est le texte du décodeur.
    /// `pres_idx` : image demandée quand le repli a eu lieu, si connue.
    FellBackToSoftware {
        pres_idx: Option<u32>,
        reason: MsgRef,
    },
    /// Images décodées malgré une erreur du flux depuis la notification précédente ; `count`
    /// compte aussi celles dont le détail a été jeté faute de lecteur. `first_decode_idx` :
    /// première de celles dont le détail reste, absent si toutes ont été jetées.
    CorruptFrames {
        count: u32,
        first_decode_idx: Option<u32>,
    },
}

/// Octets d'une image rendue, hors JSON : plans dans l'ordre de [`FrameDescriptor::planes`].
#[derive(Debug)]
pub struct FramePixels {
    pub(crate) frame: Arc<DecodedFrame>,
}

impl FramePixels {
    /// Plans de l'image, chacun de `PlaneDesc::len` octets.
    #[must_use]
    pub fn planes(&self) -> &[Vec<u8>] {
        &self.frame.image.planes
    }

    /// Taille totale en octets (somme des plans).
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.frame.image.byte_len()
    }
}
