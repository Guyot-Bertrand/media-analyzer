//! Messages émis par l'espace de travail (identifiants Fluent, jamais de phrase).

use ma_core::MsgDef;

/// Dossier de travail sur un système de fichiers réseau : repli sur un dossier local.
pub(crate) const WORKDIR_REMOTE: MsgDef = MsgDef {
    id: "store-workdir-remote",
    params: &["dir", "fallback"],
};

/// Dossier de repli refusé : lien symbolique, propriétaire différent ou droits trop ouverts.
pub(crate) const WORKDIR_UNSAFE: MsgDef = MsgDef {
    id: "store-workdir-unsafe",
    params: &["dir", "reason"],
};

/// Messages déclarés par la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[WORKDIR_REMOTE, WORKDIR_UNSAFE];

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
