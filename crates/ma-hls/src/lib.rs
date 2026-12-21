//! Lecture des playlists HLS (RFC 8216 et sa révision, `draft-pantos-hls-rfc8216bis`) en modèle
//! typé, sans réseau : [`parse`] reçoit le texte (déjà lu, plafonné à `ma_net::MAX_TEXT_BYTES`
//! par l'appelant) et l'emplacement de la playlist, contre lequel les URI sont résolues.
//!
//! - **Positions** : chaque élément du modèle garde la ligne (à partir de 1) d'où il vient ; la
//!   vue Manifeste et les messages y renvoient.
//! - **Tolérance** : CRLF, BOM UTF-8, espaces de fin, lignes vides, commentaires et balises
//!   inconnues n'arrêtent pas la lecture. Seul un texte sans `#EXTM3U` en tête est refusé
//!   ([`HlsError::NotHls`]).
//! - **Règles de syntaxe** qui ne demandent que le texte : constats typés ([`Finding`], clé
//!   Fluent et paramètres, jamais de phrase ; voir [`messages`]). Sous-famille [`SUB_FAMILY`]
//!   de la famille [`ma_core::Family::Hls`] ([`Finding::to_message`]).
//! - **Ressources bornées** : lecture linéaire en un passage ; au plus
//!   [`MAX_FINDINGS_PER_MESSAGE`] constats par message (les suivants sont comptés dans
//!   `hls-findings-capped`), valeurs citées tronquées à [`MAX_PARAM_CHARS`] caractères.

mod attr;
pub mod messages;
mod model;
mod parse;

use ma_core::{Family, Message, MsgDef, Param, Severity};

pub use model::{
    ByteRange, Cue, CueKind, DateRange, Key, KeyMethod, MapRef, MasterPlaylist, MediaPlaylist,
    MediaSegment, Playlist, PlaylistType, Rendition, RenditionKind, Variant,
};
pub use parse::parse;
pub use url::Url;

/// Sous-famille des messages de lecture et de syntaxe.
pub const SUB_FAMILY: &str = "Parsing";

/// Constats gardés au plus par message (une playlist hostile peut porter des millions de
/// balises fautives).
pub const MAX_FINDINGS_PER_MESSAGE: usize = 1_000;

/// Caractères gardés au plus d'une valeur du manifeste citée dans un constat.
pub const MAX_PARAM_CHARS: usize = 120;

/// Texte refusé.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HlsError {
    /// La première ligne non vide n'est pas `#EXTM3U` (message
    /// [`messages::HLS_NOT_A_PLAYLIST`]).
    #[error("pas une playlist HLS (#EXTM3U absent)")]
    NotHls,
}

/// Constat de la lecture : ligne (à partir de 1 ; 0 pour `hls-findings-capped`), message,
/// gravité et paramètres déclarés par `def`, dans leur ordre.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub line: u32,
    pub def: &'static MsgDef,
    pub severity: Severity,
    pub params: Vec<(&'static str, Param)>,
}

impl Finding {
    /// Message du rapport : famille HLS, sous-famille [`SUB_FAMILY`], mêmes paramètres. La
    /// playlist et la ligne (renvoi vers la vue Manifeste) sont ajoutées par l'appelant, qui
    /// seul sait de quelle playlist il s'agit.
    #[must_use]
    pub fn to_message(&self) -> Message {
        self.params.iter().fold(
            Message::new(self.def, self.severity, Family::Hls, SUB_FAMILY),
            |m, (name, value)| m.param(name, value.clone()),
        )
    }
}
