//! Modèle commun d'un manifeste OTT ouvert (HLS en M8a, DASH en M8d) : variantes, rendus et
//! constats de lecture, tels que lus **une fois** à l'ouverture ([`crate::ott::open_manifest`]).
//! Une variante s'ouvre ensuite depuis ce modèle, sans relire sa playlist (décision 3).

use std::collections::HashMap;
use std::sync::Arc;

use ma_hls::{Finding, MediaPlaylist, RenditionKind};
use ma_io::NetErrorKind;

use super::{KeyInfo, SegmentTable, VariantRef};
use crate::registry::Location;

/// Format d'un manifeste.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OttFormat {
    Hls,
}

/// Manifeste ouvert : playlist maître (ou playlist média seule, vue comme une variante unique),
/// et chaque playlist média déjà lue.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // drapeaux du manifeste lu, indépendants
pub struct OttManifest {
    /// Emplacement du manifeste (maître, ou playlist média ouverte directement).
    pub location: Location,
    pub format: OttFormat,
    /// Une playlist média au moins est en direct (sans `EXT-X-ENDLIST`, ou `EVENT`).
    pub live: bool,
    /// Une clé de session ou une clé de segment d'une méthode autre que `NONE`.
    pub encrypted: bool,
    /// Variantes, dans l'ordre du maître (`id` = rang).
    pub variants: Vec<OttVariant>,
    /// Rendus (`EXT-X-MEDIA`), dans l'ordre du maître (`id` = rang).
    pub renditions: Vec<OttRendition>,
    /// Constats de lecture du maître et des playlists médias.
    pub findings: Vec<Finding>,
    /// Constat `i` lu dans la playlist `playlists[i]` (`"master"`, `"variant:<n>"`,
    /// `"rendition:<n>"`), paramètre de contexte du message ([`Finding::to_message_at`]).
    pub(crate) finding_playlists: Vec<String>,
    /// Playlist média de chaque variante, lue à l'ouverture (`None` : injoignable).
    pub(crate) variant_playlists: Vec<Option<Arc<MediaPlaylist>>>,
    /// Playlist média de chaque rendu (`None` : sans `URI`, ou injoignable).
    pub(crate) rendition_playlists: Vec<Option<Arc<MediaPlaylist>>>,
    /// Le manifeste est une playlist média ouverte directement (variante 0, sans maître).
    pub(crate) media_only: bool,
    /// Playlists médias non lues faute de budget (`MAX_MEDIA_PLAYLISTS`, texte et segments
    /// cumulés) : leurs variantes valent `error: Some(TooLarge)` ; un message
    /// `ott-manifest-budget` au rapport.
    pub(crate) budget_skipped: u32,
    /// `EXT-X-INDEPENDENT-SEGMENTS` dans le maître (vaut pour toutes ses variantes).
    pub(crate) independent_segments: bool,
    /// Groupe `AUDIO` de chaque variante (contrôle de `AVERAGE-BANDWIDTH`, flux de variante
    /// entier).
    pub(crate) variant_audio: Vec<Option<String>>,
    /// Texte de chaque playlist lue (`"master"`, `"variant:<n>"`, `"rendition:<n>"`), tel que
    /// reçu (`manifest_text` du moteur) ; borné par le budget de lecture du manifeste.
    pub(crate) texts: HashMap<String, Arc<str>>,
    /// Origine d'une copie locale (`NET.DL.02`) : lue à côté d'un manifeste ouvert en fichier
    /// ([`super::copy::read_origin`]) ; `None` pour un manifeste distant ou sans origine.
    pub local_copy: Option<super::copy::CopyOrigin>,
    /// Playlists d'une copie locale qui ont un texte d'origine (`<nom>.orig`, `NET.DL.02`), par
    /// clé de [`Self::texts`] : chemin de la playlist locale. Seule l'existence est relevée à
    /// l'ouverture ; le texte est lu à la demande ([`Self::original_text`], revue I1/S17).
    pub(crate) originals: HashMap<String, std::path::PathBuf>,
    /// Dossier de la copie locale ouverte (celui du manifeste) : un original n'est lu que
    /// dedans.
    pub(crate) copy_root: Option<std::path::PathBuf>,
}

impl OttManifest {
    /// Constats de lecture en messages du rapport, chacun situé dans sa playlist.
    #[must_use]
    pub fn finding_messages(&self) -> Vec<ma_core::Message> {
        let mut out: Vec<ma_core::Message> = self
            .findings
            .iter()
            .zip(&self.finding_playlists)
            .map(|(f, p)| f.to_message_at(p))
            .collect();
        if self.budget_skipped > 0 {
            out.push(
                ma_core::Message::new(
                    &crate::messages::OTT_MANIFEST_BUDGET,
                    ma_core::Severity::Warning,
                    ma_core::Family::Hls,
                    super::VARIANT_SUB_FAMILY,
                )
                .param(
                    "skipped",
                    ma_core::Param::UInt(u64::from(self.budget_skipped)),
                )
                .param(
                    "max",
                    ma_core::Param::UInt(super::MAX_MEDIA_PLAYLISTS as u64),
                ),
            );
        }
        if let Some(origin) = &self.local_copy {
            let url = ma_core::Param::Text(origin.url.to_string());
            out.push(
                ma_core::Message::new(
                    &crate::messages::OTT_LOCAL_COPY,
                    ma_core::Severity::Info,
                    ma_core::Family::Hls,
                    super::VARIANT_SUB_FAMILY,
                )
                .param("url", url.clone()),
            );
            if origin.live {
                out.push(
                    ma_core::Message::new(
                        &crate::messages::OTT_LOCAL_COPY_LIVE,
                        ma_core::Severity::Warning,
                        ma_core::Family::Hls,
                        super::VARIANT_SUB_FAMILY,
                    )
                    .param("url", url),
                );
            }
        }
        out
    }

    /// La playlist média a été ouverte directement, sans maître.
    #[must_use]
    pub fn is_media_playlist(&self) -> bool {
        self.media_only
    }

    /// Texte d'une playlist lue à l'ouverture : `"master"`, `"variant:<n>"` ou
    /// `"rendition:<n>"` ; `None` si elle n'a pas été lue (injoignable, hors budget, rendu sans
    /// `URI`). Une playlist partagée par plusieurs variantes est rangée sous la 1re seulement.
    #[must_use]
    pub fn text(&self, playlist: &str) -> Option<&Arc<str>> {
        self.texts.get(playlist)
    }

    /// La playlist `playlist` d'une copie locale a un texte d'origine (relevé à l'ouverture).
    #[must_use]
    pub fn has_original(&self, playlist: &str) -> bool {
        self.originals.contains_key(playlist)
    }

    /// Texte d'origine (`<nom>.orig`) de la playlist `playlist` d'une copie locale, lu
    /// maintenant (un fichier, au plus `MAX_TEXT_BYTES`, dans le dossier de la copie) ; `None`
    /// s'il n'existe pas, plus, ou sort de la copie (vue Manifeste, « Voir l'original »).
    #[must_use]
    pub fn original_text(&self, playlist: &str) -> Option<String> {
        let root = self.copy_root.as_deref()?;
        super::copy::read_original(self.originals.get(playlist)?, root)
    }

    /// Variante ouverte d'office : celle d'une playlist média ouverte directement, ou la seule
    /// variante vidéo lisible d'un maître ; `None` sinon (choix laissé à l'utilisateur).
    #[must_use]
    pub fn auto_variant(&self) -> Option<VariantRef> {
        super::hls::auto_variant(self)
    }

    /// Variante vidéo (une résolution, aucun `CODECS`, ou un codec vidéo dans `CODECS`).
    #[must_use]
    pub fn is_video_variant(&self, variant: u32) -> bool {
        self.variants
            .get(variant as usize)
            .is_some_and(super::hls::is_video)
    }

    /// Playlist média (modèle lu) de la variante ou du rendu `which` ; `None` si elle n'a pas
    /// été lue.
    #[must_use]
    pub fn playlist(&self, which: VariantRef) -> Option<Arc<MediaPlaylist>> {
        match which {
            VariantRef::Variant(n) => self.variant_playlists.get(n as usize).cloned().flatten(),
            VariantRef::Rendition(n) => self.rendition_playlists.get(n as usize).cloned().flatten(),
        }
    }
}

/// Variante d'un manifeste : attributs du maître et résumé de sa playlist média.
#[derive(Debug, Clone, PartialEq)]
pub struct OttVariant {
    /// Rang dans le maître (0 pour une playlist média ouverte directement).
    pub id: u32,
    /// URI de la playlist média, résolue, entière (identifiants compris).
    pub uri: String,
    pub bandwidth: Option<u64>,
    pub average_bandwidth: Option<u64>,
    pub codecs: Option<String>,
    pub resolution: Option<(u32, u32)>,
    pub frame_rate: Option<f64>,
    /// Segments listés (0 si la playlist est injoignable).
    pub segments: u32,
    /// Somme des `EXTINF`, en secondes.
    pub duration: f64,
    /// Segments listés par la playlist (données de la playlist seulement : les segments
    /// reconstitués vivent dans [`super::Reconstructed`], tenu par l'état de manifeste du
    /// moteur).
    pub listed: u32,
    /// Durée déclarée des segments listés (somme des `EXTINF`), en secondes.
    pub listed_duration: f64,
    /// Plus court et plus long `EXTINF` (0 sans segment).
    pub min_duration: f64,
    pub max_duration: f64,
    /// Première clé d'une méthode autre que `NONE` (segments chiffrés ou protégés).
    pub encryption: Option<KeyInfo>,
    pub live: bool,
    /// Playlist média injoignable ou illisible : la variante ne s'ouvre pas.
    pub error: Option<NetErrorKind>,
}

/// Rendu d'un manifeste (`EXT-X-MEDIA`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OttRendition {
    /// Rang dans le maître.
    pub id: u32,
    pub kind: RenditionKind,
    pub group_id: String,
    pub name: String,
    pub language: Option<String>,
    pub default: bool,
    pub autoselect: bool,
    /// URI de la playlist média, résolue, entière (`None` : rendu porté par les
    /// variantes).
    pub uri: Option<String>,
}

/// Partie OTT d'un média ouvert ([`crate::MediaFile::ott`]) : le manifeste, la variante ouverte
/// et sa table des segments (`None` : manifeste seul, ou variante refusée).
#[derive(Debug, Clone)]
pub struct OttMedia {
    pub manifest: Arc<OttManifest>,
    pub variant: Option<VariantRef>,
    pub table: Option<Arc<SegmentTable>>,
}
