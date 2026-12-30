//! Messages des erreurs réseau (identifiants Fluent, jamais de phrase) : une clé par genre de
//! [`NetErrorKind`], plus l'avertissement d'un certificat ignoré. Correspondance : voir la
//! documentation de la crate.

use ma_core::{MsgDef, Param};

use crate::NetError;
use ma_io::{NetErrorKind, NotCopied};

/// Hôte injoignable (résolution, connexion refusée ou coupée).
pub const NET_UNREACHABLE: MsgDef = MsgDef {
    id: "net-unreachable",
    params: &["url", "detail"],
};
/// Délai dépassé.
pub const NET_TIMEOUT: MsgDef = MsgDef {
    id: "net-timeout",
    params: &["url", "detail"],
};
/// Statut HTTP d'échec.
pub const NET_STATUS: MsgDef = MsgDef {
    id: "net-status",
    params: &["status", "url", "detail"],
};
/// Certificat refusé, ou fichier d'autorités illisible.
pub const NET_CERTIFICATE: MsgDef = MsgDef {
    id: "net-certificate",
    params: &["url", "detail"],
};
/// Réponse non conforme ou coupée, boucle de redirections.
pub const NET_PROTOCOL: MsgDef = MsgDef {
    id: "net-protocol",
    params: &["url", "detail"],
};
/// Corps au-delà du plafond (serveur sans lecture partielle et ressource de plus de 64 Mio,
/// ou playlist de plus de 16 Mio).
pub const NET_TOO_LARGE: MsgDef = MsgDef {
    id: "net-too-large",
    params: &["url", "limit"],
};
/// Requête annulée.
pub const NET_CANCELLED: MsgDef = MsgDef {
    id: "net-cancelled",
    params: &["url"],
};
/// URI refusée sans requête : un manifeste distant ne désigne que des ressources HTTP(S).
pub const NET_REFUSED: MsgDef = MsgDef {
    id: "net-refused",
    params: &["url"],
};
/// Ressource absente d'une copie locale, jamais demandée au serveur ; `why` : [`not_copied_code`].
pub const NET_NOT_COPIED: MsgDef = MsgDef {
    id: "net-not-copied",
    params: &["url", "why"],
};
/// Fichier d'une copie locale qui manque, ne se lit pas ou a changé : la copie est en cause, pas le
/// contenu.
pub const NET_COPY_ALTERED: MsgDef = MsgDef {
    id: "net-copy-altered",
    params: &["url"],
};
/// Avertissement : hôte ouvert malgré une erreur de certificat (option « ignorer les erreurs
/// de certificat ») : hôte et erreur ignorée ([`crate::HttpClient::insecure_events`]).
pub const NET_TLS_INSECURE: MsgDef = MsgDef {
    id: "net-tls-insecure",
    params: &["host", "detail"],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    NET_UNREACHABLE,
    NET_TIMEOUT,
    NET_STATUS,
    NET_CERTIFICATE,
    NET_PROTOCOL,
    NET_TOO_LARGE,
    NET_CANCELLED,
    NET_REFUSED,
    NET_NOT_COPIED,
    NET_COPY_ALTERED,
    NET_TLS_INSECURE,
];

/// Cause d'une absence dans `net-not-copied`.
#[must_use]
pub fn not_copied_code(why: NotCopied) -> &'static str {
    match why {
        NotCopied::Unlisted => "unlisted",
        NotCopied::Pending => "pending",
        NotCopied::NotMedia => "not_media",
        NotCopied::Unreadable => "unreadable",
        NotCopied::Place => "place",
        NotCopied::Uncopiable => "uncopiable",
    }
}

/// Message d'une erreur de ce genre.
#[must_use]
pub fn for_kind(kind: &NetErrorKind) -> &'static MsgDef {
    match kind {
        NetErrorKind::Unreachable => &NET_UNREACHABLE,
        NetErrorKind::Timeout => &NET_TIMEOUT,
        NetErrorKind::Status(_) => &NET_STATUS,
        NetErrorKind::Certificate => &NET_CERTIFICATE,
        NetErrorKind::Protocol => &NET_PROTOCOL,
        NetErrorKind::TooLarge => &NET_TOO_LARGE,
        NetErrorKind::Cancelled => &NET_CANCELLED,
        NetErrorKind::Refused => &NET_REFUSED,
        NetErrorKind::NotCopied(_) => &NET_NOT_COPIED,
        NetErrorKind::CopyAltered => &NET_COPY_ALTERED,
    }
}

/// Paramètres du message de `e` ([`for_kind`]), dans l'ordre de sa déclaration. Pour
/// `TooLarge`, `limit` est le plafond en octets, porté par `NetError::detail`.
#[must_use]
pub fn params(e: &NetError) -> Vec<(&'static str, Param)> {
    params_of(&e.kind, &e.url, &e.detail)
}

/// Comme [`params`], depuis les champs (une erreur reçue en `IoError::Net`, sans détail).
#[must_use]
pub fn params_of(kind: &NetErrorKind, url: &str, detail: &str) -> Vec<(&'static str, Param)> {
    let url = ("url", Param::Text(url.to_string()));
    let detail_p = ("detail", Param::Text(detail.to_string()));
    match kind {
        NetErrorKind::Status(n) => vec![("status", Param::UInt(u64::from(*n))), url, detail_p],
        NetErrorKind::TooLarge => vec![
            url,
            ("limit", Param::UInt(detail.trim().parse().unwrap_or(0))),
        ],
        NetErrorKind::NotCopied(why) => {
            vec![url, ("why", Param::Text(not_copied_code(*why).to_owned()))]
        }
        NetErrorKind::Cancelled | NetErrorKind::Refused | NetErrorKind::CopyAltered => vec![url],
        _ => vec![url, detail_p],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn catalog_is_complete() {
        let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let issues = ma_testkit::check_catalog(MESSAGES, &locales);
        assert!(issues.is_empty(), "{issues:?}");
    }

    #[ma_trace::covers("NET.HTTP.06")]
    #[test]
    fn one_distinct_message_per_kind_with_declared_params() {
        let kinds = [
            NetErrorKind::Unreachable,
            NetErrorKind::Timeout,
            NetErrorKind::Status(404),
            NetErrorKind::Certificate,
            NetErrorKind::Protocol,
            NetErrorKind::TooLarge,
            NetErrorKind::Cancelled,
            NetErrorKind::Refused,
            NetErrorKind::NotCopied(NotCopied::Unlisted),
            NetErrorKind::CopyAltered,
        ];
        let mut ids: Vec<&str> = kinds.iter().map(|k| for_kind(k).id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), kinds.len());
        for kind in kinds {
            let e = NetError {
                kind: kind.clone(),
                url: "http://h/a.ts".into(),
                detail: "1024".into(),
                write: None,
            };
            let names: Vec<&str> = params(&e).iter().map(|(n, _)| *n).collect();
            assert_eq!(names, for_kind(&kind).params, "{kind:?}");
        }
        let e = NetError {
            kind: NetErrorKind::TooLarge,
            url: "u".into(),
            detail: "1024".into(),
            write: None,
        };
        assert_eq!(params(&e)[1], ("limit", Param::UInt(1024)));
    }
}
