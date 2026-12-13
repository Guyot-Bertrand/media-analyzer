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

/// Messages déclarés par la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[WORKDIR_REMOTE, WORKDIR_UNSAFE, WORKDIR_FALLBACK_REMOTE];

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
