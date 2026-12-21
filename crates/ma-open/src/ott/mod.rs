//! Sources OTT : résolveur réseau ([`NetResolver`]) et ressource segmentée
//! ([`SegmentedSource`], `ma_io::Source::Segmented`) avec sa table des segments
//! ([`SegmentTable`], `SEG.TABLE.01`).
//!
//! - **Ressource virtuelle** (`SEG.TABLE.02`) : les segments d'une variante, mis bout à bout dans
//!   l'ordre de la table, forment une suite d'octets que les lecteurs existants lisent comme un
//!   fichier. Chaque segment passe par une transformation ([`SegmentTransform`]), l'identité en
//!   M8 ([`Identity`]).
//! - **Dimensionnement** : à la construction, `NET_CONNECTIONS` requêtes en parallèle. Une plage
//!   (`EXT-X-BYTERANGE`) donne la taille sans requête ; sinon l'ouverture par le résolveur
//!   (`HEAD`) ; sinon, serveur sans `HEAD` ni lecture partielle, la lecture entière, mise en
//!   cache aussitôt (`NET.HTTP.02`). Un segment injoignable reste dans la table, `Missing`, sans
//!   octet virtuel, et le suivant est marqué discontinu (`SEG.MISSING.01`).
//! - **Lecture** : cache disque de l'espace de travail ([`ma_store::SegCache`], `SEG.TABLE.04`),
//!   puis le résolveur. Les octets virtuels ne bougent plus après la construction : un segment
//!   perdu à la lecture rend `IoError::Net`, puis [`ma_io::SourceImpl::resume_after`] le marque
//!   `Missing` et rend le début du suivant, ajouté aux discontinuités.
//! - **Annulation** (`NET.CANCEL.01`) : le jeton de la session est gardé par la source ; le
//!   dimensionnement, les lectures différées et l'anticipation l'observent par tranches de 50 ms.
//! - **Mémoire** : la table vit en mémoire, bornée par [`MAX_SEGMENTS`] (de l'ordre de 300 octets
//!   par ligne, URI comprise : environ 60 Mo à la borne).

mod segmented;
mod table;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_io::{IoError, Source};
use ma_net::{HttpClient, HttpSource};

pub use crate::messages::OTT_TOO_MANY_SEGMENTS;
pub use crate::registry::{LOCATION_UNSUPPORTED, LOCATION_VARIANT, VariantRef};
use crate::registry::{Location, Resolver, file_url_path};
pub use ma_hls::ByteRange;
pub use segmented::{Identity, SegmentTransform, SegmentedSource};
pub use table::{
    KeyInfo, SegmentMarks, SegmentOrigin, SegmentPlan, SegmentRow, SegmentState, SegmentTable,
};

/// Segments d'une variante au plus ; au-delà, refus typé ([`OTT_TOO_MANY_SEGMENTS`]).
pub const MAX_SEGMENTS: u32 = 200_000;

/// Requêtes simultanées pour le dimensionnement, la lecture des playlists, la reconstitution et
/// le contrôle (une seule constante).
pub const NET_CONNECTIONS: usize = 4;

/// Résolveur général d'une session : [`Location::File`] et URL `file://` par `files`, URL
/// `http(s)` par une [`HttpSource`] qui garde `cancel` ; [`Location::Variant`] et les autres
/// schémas sont refusés (`IoError::InvalidData`, [`LOCATION_VARIANT`],
/// [`LOCATION_UNSUPPORTED`]). Un résolveur par session : `cancel` est le jeton de la session,
/// levé par la fermeture et par le changement de variante.
pub struct NetResolver {
    pub client: Arc<HttpClient>,
    pub cancel: Arc<AtomicBool>,
    /// Fichiers ([`Location::File`] et `file://`) : [`crate::FsResolver`], ou celui des tests.
    pub files: Arc<dyn Resolver>,
}

impl std::fmt::Debug for NetResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetResolver")
            .field("client", &self.client)
            .finish_non_exhaustive()
    }
}

impl Resolver for NetResolver {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        match loc {
            Location::File(_) => self.files.open(loc),
            Location::Url(url) => match url.scheme() {
                "http" | "https" => HttpSource::open(
                    Arc::clone(&self.client),
                    url.clone(),
                    Arc::clone(&self.cancel),
                )
                .map(|s| Source::Http(Arc::new(s))),
                _ => match file_url_path(url) {
                    Some(path) => self.files.open(&Location::File(path)),
                    None => Err(IoError::InvalidData(LOCATION_UNSUPPORTED)),
                },
            },
            Location::Variant { .. } => Err(IoError::InvalidData(LOCATION_VARIANT)),
        }
    }
}

/// URL sans identifiants (`user:pass@`), pour la table et les erreurs.
pub(crate) fn redact(url: &url::Url) -> String {
    if url.username().is_empty() && url.password().is_none() {
        return url.as_str().to_string();
    }
    let mut u = url.clone();
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.to_string()
}
