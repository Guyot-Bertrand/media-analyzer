//! Sources réseau du moteur : client HTTP synchrone et annulable ([`HttpClient`]) et ressource
//! HTTP lue par position ([`HttpSource`], vue par le moteur derrière `ma_io::Source::Http`).
//!
//! - **Sans runtime asynchrone** : `ureq` (bloquant) et `rustls` (fournisseur `ring`). Les
//!   autorités de certification sont celles du système, plus un fichier PEM réglable
//!   ([`HttpConfig::ca_file`]).
//! - **Annulation** ([`HttpClient::get`], [`HttpClient::head`]) : la requête s'exécute sur un fil
//!   auxiliaire ; l'appelant attend par tranches de 50 ms et observe son jeton entre deux
//!   tranches. Annulé, il rend [`NetErrorKind::Cancelled`] sans attendre ; le fil auxiliaire se
//!   termine seul, dans la limite des délais de la requête.
//! - **Délais** : connexion ([`HttpConfig::connect_timeout`]), puis chaque lecture (en-têtes
//!   ou bloc du corps, [`HttpConfig::read_timeout`]) ; un corps qui avance lentement n'est pas
//!   en faute. `ureq` applique le même délai à chaque lecture de socket : un fil auxiliaire
//!   abandonné se termine au plus `read_timeout` après le dernier octet reçu (borne de secours
//!   sur le corps entier : débit plancher de 128 Kio/s).
//! - **Reprises** ([`HttpConfig::retries`]) : erreurs réseau (hôte injoignable, connexion ou
//!   corps coupés) et statuts 5xx. Jamais un 4xx, une erreur de certificat, un dépassement de
//!   plafond, une boucle de redirections ni un délai dépassé (le serveur s'est figé : le délai
//!   est déjà écoulé, le rejouer le multiplierait).
//! - **Plafond des corps** : `get` reçoit toujours un plafond ([`MAX_TEXT_BYTES`] pour une
//!   playlist ou une page d'index, la taille du segment ou [`MAX_UNRANGED_BYTES`] sinon).
//! - User-Agent `media-analyzer/<version>`, jamais d'identité.
//!
//! # Messages
//!
//! Le moteur n'émet aucun texte : une erreur [`NetError`] se traduit par la clé Fluent de son
//! genre ([`messages::for_kind`]) et ses paramètres ([`messages::params`]). Une clé par genre :
//!
//! | [`NetErrorKind`] | clé               | paramètres                    |
//! |------------------|-------------------|-------------------------------|
//! | `Unreachable`    | `net-unreachable` | `url`, `detail`               |
//! | `Timeout`        | `net-timeout`     | `url`, `detail`               |
//! | `Status(n)`      | `net-status`      | `status` (n), `url`, `detail` |
//! | `Certificate`    | `net-certificate` | `url`, `detail`               |
//! | `Protocol`       | `net-protocol`    | `url`, `detail`               |
//! | `TooLarge`       | `net-too-large`   | `url`, `limit` (octets)       |
//! | `Cancelled`      | `net-cancelled`   | `url`                         |
//! | `Refused`        | `net-refused`     | `url`                         |
//! | `NotCopied(_)`   | `net-not-copied`  | `url`, `why`                  |
//! | `CopyAltered`    | `net-copy-altered` | `url`                        |
//!
//! `net-tls-insecure` (`host`, `detail`) est l'avertissement d'un hôte ouvert malgré une erreur
//! de certificat, ou atteint en clair par une redirection depuis HTTPS
//! ([`HttpClient::insecure_events`] : hôte et erreur ignorée). `detail` est le diagnostic
//! technique du transport (texte de la bibliothèque, non traduit), comme un chemin. `url` est
//! l'URL telle que saisie, identifiants (`user:pass@`) compris : l'outil sert au diagnostic
//! (décision du porteur du 2026-12-22). Les journaux techniques (`Debug`, `Display`) les masquent.
//!
//! # Redirections
//!
//! Suivies par le client lui-même, 5 au plus : chaque saut vérifie (ou non, option `insecure`)
//! le certificat de l'hôte qu'il atteint, et c'est cet hôte qui est retenu. Une redirection de
//! HTTPS vers HTTP est refusée (`Protocol`), sauf avec l'option `insecure`, où elle est suivie
//! et retenue au même titre qu'un certificat ignoré.

mod client;
pub mod download;
pub mod messages;
mod source;

pub use client::{
    HttpClient, HttpConfig, HttpMeta, MAX_REDIRECTS, MAX_TEXT_BYTES, MAX_UNRANGED_BYTES, NetError,
    USER_AGENT, Want,
};
pub use ma_io::NetErrorKind;
pub use source::HttpSource;
