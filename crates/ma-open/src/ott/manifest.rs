//! Modèle commun d'un manifeste OTT ouvert (HLS en M8a, DASH en M8d) : variantes, rendus et
//! constats de lecture, tels que lus **une fois** à l'ouverture ([`crate::ott::open_manifest`],
//! [`crate::ott::open_dash_manifest`]). Une variante s'ouvre ensuite depuis ce modèle, sans relire
//! sa playlist ni son MPD (décision 3).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ma_core::{Family, Message};
use ma_dash::RepRef;
use ma_hls::{Finding, MediaPlaylist, RenditionKind};
use ma_io::NetErrorKind;

use super::dash::DashModel;
use super::{KeyInfo, SegmentTable, VariantRef};
use crate::registry::Location;

/// Format d'un manifeste.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OttFormat {
    Hls,
    Dash,
}

impl OttFormat {
    /// Famille des messages d'un manifeste de ce format, messages génériques `ott-*` compris
    /// (R6) : `Hls` ou `Dash`.
    #[must_use]
    pub fn family(self) -> Family {
        match self {
            OttFormat::Hls => Family::Hls,
            OttFormat::Dash => Family::Dash,
        }
    }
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
    /// Constats de lecture du maître et des playlists médias (HLS seulement ; ceux d'un MPD sont
    /// dans `messages`, avec les playlists HLS non lues).
    pub findings: Vec<Finding>,
    /// Constats d'un MPD (lecture, contrôles, adressage) déjà traduits en messages (R3), famille
    /// `Dash`, situés dans le MPD (`playlist` = `"master"`, `line`, `path`, et `variant` ou
    /// `rendition` quand le chemin désigne une Representation) ; HLS : playlists médias
    /// injoignables ou absentes d'une copie locale. Rendus par [`Self::finding_messages`].
    pub(crate) messages: Vec<Message>,
    /// Modèle DASH du MPD lu (`None` pour HLS).
    pub(crate) dash: Option<Arc<DashModel>>,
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
    /// Copie locale ouverte par sa table (`COPY.OPEN.01`) : les textes lus sont ceux d'origine.
    pub(crate) copy: Option<Arc<super::copy::open::LocalCopy>>,
    /// Playlists d'une copie locale qui ont un texte d'origine (`<nom>.orig`, `NET.DL.02`), par
    /// clé de [`Self::texts`] : chemin de la playlist locale. Seule l'existence est relevée à
    /// l'ouverture ; le texte est lu à la demande ([`Self::original_text`], revue I1/S17).
    pub(crate) originals: HashMap<String, std::path::PathBuf>,
    /// Dossier de la copie locale ouverte (celui du manifeste) : un original n'est lu que
    /// dedans.
    pub(crate) copy_root: Option<std::path::PathBuf>,
    /// Copie locale d'un MPD sans aucun fichier de la variante qui s'ouvrirait d'office, relevé à
    /// l'ouverture.
    pub(crate) first_absent: bool,
}

/// Voir [`OttManifest::lacking`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Lacking {
    /// HLS.
    pub variants: HashSet<u32>,
    /// HLS.
    pub renditions: HashSet<u32>,
    /// DASH : toute Representation, texte et images compris.
    pub reps: HashSet<RepRef>,
}

impl OttManifest {
    /// Constats de lecture en messages du rapport, chacun situé dans sa playlist (ou dans le
    /// MPD). Les messages génériques `ott-*` sont de la famille du format
    /// ([`OttFormat::family`], R6).
    #[must_use]
    pub fn finding_messages(&self) -> Vec<ma_core::Message> {
        let family = self.format.family();
        let mut out: Vec<ma_core::Message> = self
            .findings
            .iter()
            .zip(&self.finding_playlists)
            .map(|(f, p)| f.to_message_at(p))
            .collect();
        out.extend(self.messages.iter().cloned());
        if self.budget_skipped > 0 {
            out.push(
                ma_core::Message::new(
                    &crate::messages::OTT_MANIFEST_BUDGET,
                    ma_core::Severity::Warning,
                    family,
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
                    family,
                    super::VARIANT_SUB_FAMILY,
                )
                .param("url", url.clone()),
            );
            if origin.live {
                out.push(
                    ma_core::Message::new(
                        &crate::messages::OTT_LOCAL_COPY_LIVE,
                        ma_core::Severity::Warning,
                        family,
                        super::VARIANT_SUB_FAMILY,
                    )
                    .param("url", url),
                );
            }
        }
        if self.copy.as_ref().is_some_and(|c| !c.head.done) {
            out.push(ma_core::Message::new(
                &crate::messages::OTT_LOCAL_COPY_PARTIAL,
                ma_core::Severity::Info,
                family,
                super::VARIANT_SUB_FAMILY,
            ));
        }
        out
    }

    /// Copie locale ouverte par sa table ; `None` pour tout autre manifeste.
    #[must_use]
    pub fn copy(&self) -> Option<&Arc<super::copy::open::LocalCopy>> {
        self.copy.as_ref()
    }

    /// Ce dont une partie du contenu n'est pas dans la copie locale : jamais jugé en entier. Vide
    /// pour un manifeste qui n'est pas une copie ouverte par sa table.
    #[must_use]
    pub fn lacking(&self) -> Lacking {
        let mut out = Lacking::default();
        let Some(copy) = &self.copy else {
            return out;
        };
        if let Some(m) = &self.dash {
            out.reps = super::dash::lacking(m, copy);
            return out;
        }
        let lacks = |p: Option<&Arc<MediaPlaylist>>, uri: Option<&str>, unread: bool| match p {
            Some(p) => {
                let mut map = None;
                // Un segment déclaré absent (`EXT-X-GAP`) n'est jamais demandé.
                p.segments.iter().filter(|s| !s.gap).any(|s| {
                    let new = s.map.as_ref().filter(|m| map != Some(Arc::as_ptr(m)));
                    map = s.map.as_ref().map(Arc::as_ptr);
                    let init = new.and_then(|m| m.uri.url().ok());
                    let own = s.uri.url().ok();
                    own.into_iter().chain(init).any(|u| copy.is_without(&u))
                })
            }
            None => uri.is_some() && !unread,
        };
        for (v, p) in self.variants.iter().zip(&self.variant_playlists) {
            if lacks(p.as_ref(), Some(&v.uri), v.error.is_some()) {
                out.variants.insert(v.id);
            }
        }
        for (r, p) in self.renditions.iter().zip(&self.rendition_playlists) {
            if lacks(p.as_ref(), r.uri.as_deref(), r.error.is_some()) {
                out.renditions.insert(r.id);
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

    /// Variante ouverte d'office : HLS, celle d'une playlist média ouverte directement, ou la
    /// seule variante vidéo lisible d'un maître ; DASH, la première quand chaque Period a une
    /// seule Representation vidéo (`DASH.VAR.04`) ; `None` sinon (choix laissé à
    /// l'utilisateur).
    #[must_use]
    pub fn auto_variant(&self) -> Option<VariantRef> {
        match self.format {
            OttFormat::Hls => super::hls::auto_variant(self),
            OttFormat::Dash => super::dash::auto_variant(self),
        }
    }

    /// Variante vidéo : HLS, une résolution, aucun `CODECS`, ou un codec vidéo dans `CODECS` ;
    /// DASH, toute variante (les variantes d'un MPD sont ses Representations vidéo).
    #[must_use]
    pub fn is_video_variant(&self, variant: u32) -> bool {
        let v = self.variants.get(variant as usize);
        match self.format {
            OttFormat::Hls => v.is_some_and(super::hls::is_video),
            OttFormat::Dash => v.is_some(),
        }
    }

    /// Modèle DASH du MPD lu ; `None` pour un manifeste HLS.
    #[must_use]
    pub fn dash(&self) -> Option<&Arc<DashModel>> {
        self.dash.as_ref()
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
    /// URI de la playlist média, résolue, entière (identifiants compris) ; DASH : celle du 1er
    /// segment. **À montrer seulement** : en DASH elle peut être tronquée
    /// ([`super::MAX_SHOWN_URI_BYTES`]) ou désigner une ressource refusée ; rien ne s'ouvre par
    /// elle (les segments se lisent par [`super::DashModel::segments`]).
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
    /// Première clé d'une méthode autre que `NONE` (segments chiffrés ou protégés). DASH :
    /// `ContentProtection` de la Representation ou de son `AdaptationSet` ; `method` = schéma de
    /// chiffrement (`cenc`, `cbcs`), `keyformat` = `urn:uuid:` du 1er système DRM.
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
    /// HLS : playlist média injoignable ou illisible (`None` aussi pour un rendu sans `URI`, ou
    /// absent d'une copie locale) ; DASH : toujours `None`.
    pub error: Option<NetErrorKind>,
}

/// Partie OTT d'un média ouvert ([`crate::MediaFile::ott`]) : le manifeste, la variante ouverte
/// et sa table des segments (`None` : manifeste seul, ou variante refusée).
#[derive(Debug, Clone)]
pub struct OttMedia {
    pub manifest: Arc<OttManifest>,
    pub variant: Option<VariantRef>,
    pub table: Option<Arc<SegmentTable>>,
}
