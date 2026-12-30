//! Entrées/sorties du moteur : lectures positionnelles (jamais de `mmap`), cache de blocs
//! alignés avec lecture anticipée, détection de fichier tronqué ou modifié ; lecture de la tête
//! d'une ressource pour la détection de son format ([`read_head`], seule règle du moteur).

mod cache;
mod cancel;
mod head;
mod health;
mod locality;
mod source;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

use std::io;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub use cache::{BlockCache, CacheConfig, IoStats};
pub use cancel::{Cancel, EitherCancel};
pub use head::{HeadError, PROBE_BYTES, Source, SourceImpl, read_head};
pub use health::{REVALIDATE_EVERY, SourceHealth};
pub use locality::{Locality, fs_locality, path_locality};
pub use source::{FileIdentity, FileSource};

/// Erreur d'entrée/sortie. Aucune ne provoque de panique : le fichier tronqué ou
/// remplacé est signalé, l'appelant garde ce qu'il a déjà lu.
///
/// L'URL de [`IoError::Net`] est gardée entière (montrée à l'utilisateur, identifiants compris,
/// décision du porteur du 2026-12-22) ; les formes de journal (`Debug`, `Display`) la masquent
/// ([`ma_core::mask_userinfo`]), comme celles de `ma_net::NetError`.
#[derive(thiserror::Error)]
pub enum IoError {
    /// Le fichier est plus court que lors de l'ouverture.
    #[error("fichier tronqué : {expected_len} octets attendus, {actual_len} présents")]
    Truncated { expected_len: u64, actual_len: u64 },
    /// Le fichier a été modifié ou remplacé depuis l'ouverture.
    #[error("fichier modifié depuis l'ouverture")]
    Modified,
    /// Paramètre invalide (identifiant stable, non traduit).
    #[error("données invalides : {0}")]
    InvalidData(&'static str),
    /// Erreur du système d'exploitation.
    #[error(transparent)]
    Os(#[from] io::Error),
    /// Échec d'une requête réseau (source HTTP ou segmentée).
    #[error("réseau : {kind:?} ({})", ma_core::mask_userinfo(url))]
    Net { kind: NetErrorKind, url: String },
}

/// Forme de journal : identifiants d'URL de [`IoError::Net`] masqués.
impl std::fmt::Debug for IoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IoError::Truncated {
                expected_len,
                actual_len,
            } => f
                .debug_struct("Truncated")
                .field("expected_len", expected_len)
                .field("actual_len", actual_len)
                .finish(),
            IoError::Modified => f.write_str("Modified"),
            IoError::InvalidData(id) => f.debug_tuple("InvalidData").field(id).finish(),
            IoError::Os(e) => f.debug_tuple("Os").field(e).finish(),
            IoError::Net { kind, url } => f
                .debug_struct("Net")
                .field("kind", kind)
                .field("url", &ma_core::mask_userinfo(url))
                .finish(),
        }
    }
}

/// Pourquoi une copie locale n'a pas une ressource. Un échec du réseau noté par la copie garde son
/// propre genre ([`NetErrorKind::Status`]…).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotCopied {
    /// La copie ne la cite pas : pas choisie.
    Unlisted,
    /// Copie interrompue avant de la recevoir.
    Pending,
    /// Le serveur a donné un manifeste à sa place.
    NotMedia,
    /// Playlist reçue illisible.
    Unreadable,
    /// Son fichier n'a pas pu être écrit.
    Place,
    /// Sa Representation ne se copie pas : le MPD réécrit ne pourrait pas la désigner.
    Uncopiable,
}

/// Genre d'échec d'une requête réseau ([`IoError::Net`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetErrorKind {
    /// Hôte injoignable (résolution, connexion refusée ou coupée).
    Unreachable,
    /// Délai dépassé (connexion, en-têtes ou corps).
    Timeout,
    /// Statut HTTP d'échec.
    Status(u16),
    /// Certificat refusé (TLS).
    Certificate,
    /// Réponse non conforme au protocole.
    Protocol,
    /// Corps au-delà du plafond de l'appel.
    TooLarge,
    /// Requête annulée.
    Cancelled,
    /// URI refusée sans requête par la règle d'origine : un manifeste distant ne désigne que des
    /// ressources HTTP(S), jamais un fichier local (`file://`).
    Refused,
    /// Copie locale : la ressource n'y est pas, et n'est pas demandée au serveur.
    NotCopied(NotCopied),
    /// Copie locale : le fichier que cite la table manque, ne se lit pas ou n'a plus sa taille.
    CopyAltered,
}

impl IoError {
    /// Identifiant de `InvalidData` d'un indexeur (`ma-ts`, ES brut de `ma-open`) arrêté par
    /// une panique.
    pub const INDEX_PANIC: &'static str = "ma-index-panic";
    /// Identifiant de `InvalidData` d'une ouverture (`ma-open`) interrompue par une panique.
    pub const OPEN_PANIC: &'static str = "ma-open-panic";

    /// L'erreur signale la panique d'un fil ([`IoError::INDEX_PANIC`],
    /// [`IoError::OPEN_PANIC`]) : une erreur interne, pas une entrée/sortie.
    #[must_use]
    pub fn is_panic(&self) -> bool {
        matches!(self, IoError::InvalidData(id) if *id == Self::INDEX_PANIC || *id == Self::OPEN_PANIC)
    }
}

impl From<IoError> for io::Error {
    fn from(e: IoError) -> Self {
        match e {
            IoError::Truncated { .. } => io::Error::new(io::ErrorKind::UnexpectedEof, e),
            IoError::Net {
                kind: NetErrorKind::Timeout,
                ..
            } => io::Error::new(io::ErrorKind::TimedOut, e),
            IoError::Modified | IoError::Net { .. } => io::Error::other(e),
            IoError::InvalidData(_) => io::Error::new(io::ErrorKind::InvalidData, e),
            IoError::Os(inner) => inner,
        }
    }
}

/// Source lisible par position, partageable entre fils.
pub trait ReadAt: Send + Sync {
    /// Taille du fichier à l'ouverture.
    fn len(&self) -> u64;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Lit à partir de `offset`. Une lecture courte signifie la fin du fichier.
    ///
    /// Un enveloppant (cache, barrière, compteur) doit aussi transmettre
    /// [`ReadAt::resume_point`] et [`ReadAt::failure_start`] à la source qu'il enveloppe : sans
    /// eux, une passe s'arrête au premier segment perdu au lieu de le sauter.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError>;

    /// [`ReadAt::read_at`] qu'on peut arrêter : `stop` levé, une source distante n'attend plus la
    /// réponse et rend `IoError::Net { kind: Cancelled }`. Défaut : `read_at`, menée au bout.
    ///
    /// Un enveloppant la transmet aussi à la source qu'il enveloppe.
    fn read_until(
        &self,
        offset: u64,
        buf: &mut [u8],
        stop: &Arc<AtomicBool>,
    ) -> Result<usize, IoError> {
        let _ = stop;
        self.read_at(offset, buf)
    }

    /// Après une lecture en échec qui commençait à `failed_offset` : octet où reprendre la
    /// lecture séquentielle, ou `None` (arrêt). Défaut `None` ; [`Source`] y rend
    /// [`Source::resume_after`] (une source segmentée y marque le segment perdu et déclare une
    /// discontinuité).
    fn resume_point(&self, failed_offset: u64) -> Option<u64> {
        let _ = failed_offset;
        None
    }

    /// Début du premier segment en échec à partir de celui qui contient `offset` : une lecture
    /// de `[offset, début)` ne touche que des segments sains. Défaut `None` ; [`Source`] y rend
    /// [`Source::failed_segment_start`].
    fn failure_start(&self, offset: u64) -> Option<u64> {
        let _ = offset;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_error_maps_to_std_kinds() {
        use std::io::{Error, ErrorKind};
        let k = |e: IoError| Error::from(e).kind();
        assert_eq!(
            k(IoError::Truncated {
                expected_len: 3,
                actual_len: 1
            }),
            ErrorKind::UnexpectedEof
        );
        assert_eq!(k(IoError::Modified), ErrorKind::Other);
        assert_eq!(k(IoError::InvalidData("x")), ErrorKind::InvalidData);
        let net = |kind| IoError::Net {
            kind,
            url: "http://h/".into(),
        };
        assert_eq!(k(net(NetErrorKind::Timeout)), ErrorKind::TimedOut);
        assert_eq!(k(net(NetErrorKind::Status(500))), ErrorKind::Other);
        assert_eq!(
            k(IoError::Os(Error::from(ErrorKind::NotFound))),
            ErrorKind::NotFound
        );
        let e: IoError = Error::from(ErrorKind::PermissionDenied).into();
        assert!(matches!(e, IoError::Os(_)));
        assert!(
            IoError::Truncated {
                expected_len: 3,
                actual_len: 1
            }
            .to_string()
            .contains('3')
        );
    }
}

#[cfg(test)]
mod log_form_tests {
    use super::*;

    #[test]
    fn net_url_credentials_masked_in_logs() {
        let e = IoError::Net {
            kind: NetErrorKind::Status(404),
            url: "https://alice:secret@cdn.example/a.ts?token=t".into(),
        };
        for log in [format!("{e:?}"), e.to_string()] {
            assert!(!log.contains("alice") && !log.contains("secret"), "{log}");
            assert!(log.contains("cdn.example/a.ts"), "{log}");
        }
        // La valeur gardée reste entière (montrée à l'utilisateur).
        let IoError::Net { url, .. } = &e else {
            unreachable!()
        };
        assert!(url.contains("alice:secret@"));
    }
}
