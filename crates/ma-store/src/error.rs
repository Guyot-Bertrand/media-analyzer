//! Erreurs du magasin.

/// Erreur du magasin de travail.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// Erreur SQLite.
    #[error("sqlite : {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Erreur d'entrée-sortie (dossier de travail, verrou, fichiers).
    #[error("e/s : {0}")]
    Io(#[from] std::io::Error),
    /// Le fil écrivain est arrêté.
    #[error("écrivain arrêté")]
    WriterStopped,
    /// La base a été supprimée (`discard`) : toute opération rend cette erreur.
    #[error("base supprimée")]
    Discarded,
    /// Recherche plein texte indisponible dans la SQLite embarquée.
    #[error("recherche plein texte indisponible")]
    SearchUnavailable,
}
