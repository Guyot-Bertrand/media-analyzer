//! Messages émis par l'espace de travail (identifiants Fluent, jamais de phrase).

use ma_core::MsgDef;

/// Dossier de travail sur un système de fichiers réseau : repli sur un dossier local.
pub(crate) const WORKDIR_REMOTE: MsgDef = MsgDef {
    id: "store-workdir-remote",
    params: &["dir", "fallback"],
};

/// Dossier de travail ou de repli refusé : lien symbolique, propriétaire différent, droits trop
/// ouverts, ancêtre non sûr (`ancestor`) ou dossier remplacé depuis l'ouverture (`replaced`).
pub(crate) const WORKDIR_UNSAFE: MsgDef = MsgDef {
    id: "store-workdir-unsafe",
    params: &["dir", "reason"],
};

/// Dossier principal sur un système de fichiers réseau, et repli `dir` sur un réseau aussi :
/// ouverture refusée.
pub(crate) const WORKDIR_FALLBACK_REMOTE: MsgDef = MsgDef {
    id: "store-workdir-fallback-remote",
    params: &["dir"],
};

/// Borne de l'espace de travail atteinte par la base seule (réglage `workspace.max_size_mib`,
/// `max` en Mio) : l'indexation s'arrête comme une annulation, résultats partiels gardés. Un
/// segment refusé par le cache a son propre message ([`CACHE_FULL`]).
pub const WORKSPACE_FULL: MsgDef = MsgDef {
    id: "store-workspace-full",
    params: &["max"],
};

/// Segment d'une source segmentée plus gros que la place libérable de l'espace de travail
/// (`max` en Mio) : servi sans être gardé en cache, l'indexation continue. Signalé une fois par
/// contenu (par la source segmentée de `ma-open`).
pub const CACHE_FULL: MsgDef = MsgDef {
    id: "store-cache-full",
    params: &["max"],
};

/// Moins de place libre sur le disque du dossier `dir` (`free` Mio) que la borne de l'espace
/// (`max` Mio) : signalé à l'ouverture, sans échec.
pub const WORKSPACE_LOW_DISK: MsgDef = MsgDef {
    id: "store-workspace-low-disk",
    params: &["dir", "free", "max"],
};

/// Vidage de l'espace de travail refusé : un contenu est ouvert.
pub const WORKSPACE_BUSY: MsgDef = MsgDef {
    id: "store-workspace-busy",
    params: &[],
};

/// Messages déclarés par la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    WORKDIR_REMOTE,
    WORKDIR_UNSAFE,
    WORKDIR_FALLBACK_REMOTE,
    WORKSPACE_FULL,
    CACHE_FULL,
    WORKSPACE_LOW_DISK,
    WORKSPACE_BUSY,
];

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
}
