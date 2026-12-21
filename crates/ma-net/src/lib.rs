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
//!   en faute. Le corps entier a en plus une borne large (débit plancher de 128 Kio/s), qui
//!   limite la vie d'un fil auxiliaire abandonné.
//! - **Reprises** ([`HttpConfig::retries`]) : erreurs réseau (hôte injoignable, connexion ou
//!   corps coupés) et statuts 5xx. Jamais un 4xx, une erreur de certificat, un dépassement de
//!   plafond, une boucle de redirections ni un délai dépassé (le serveur s'est figé : le délai
//!   est déjà écoulé, le rejouer le multiplierait).
//! - **Plafond des corps** : `get` reçoit toujours un plafond ([`MAX_TEXT_BYTES`] pour une
//!   playlist ou une page d'index, la taille du segment ou [`MAX_UNRANGED_BYTES`] sinon).
//! - User-Agent `media-analyzer/<version>`, jamais d'identité ; 5 redirections au plus.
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
//!
//! `net-tls-insecure` (`host`) est l'avertissement d'un hôte ouvert malgré une erreur de
//! certificat ([`HttpClient::insecure_hosts`]). `detail` est le diagnostic technique du
//! transport (texte de la bibliothèque, non traduit), comme un chemin.

mod client;
pub mod messages;
mod source;

pub use client::{
    HttpClient, HttpConfig, HttpMeta, MAX_REDIRECTS, MAX_TEXT_BYTES, MAX_UNRANGED_BYTES, NetError,
    USER_AGENT,
};
pub use ma_io::NetErrorKind;
pub use source::HttpSource;
