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
    /// Le fil écrivain s'est arrêté sur cette erreur SQLite (rendue par toute opération
    /// d'écriture suivante, `flush` compris).
    #[error("écrivain arrêté sur erreur : {0}")]
    WriterFailed(std::sync::Arc<rusqlite::Error>),
    /// `first + n` dépasse `u32::MAX` (rang d'image).
    #[error("rang d'image hors de u32")]
    FrameIndexOverflow,
    /// La base a été supprimée (`discard`) : toute opération rend cette erreur.
    #[error("base supprimée")]
    Discarded,
    /// Dossier de travail (principal ou de repli) refusé (lien symbolique, propriétaire ou
    /// droits) : message Fluent `store-workdir-unsafe` (en boîte : un `Message` est grand).
    #[error("dossier de travail non sûr ({})", .0.id)]
    UnsafeWorkDir(Box<ma_core::Message>),
    /// Détail d'images qui n'est pas fait de lignes entières (`row_len` nul ou ne divisant pas
    /// `len`).
    #[error("lignes de détail invalides ({len} octets, lignes de {row_len})")]
    BadRowLength { len: usize, row_len: usize },
    /// Détail d'une image donnée pour validé (`Detail::Stored`) mais absent de la base :
    /// invariant rompu entre la table compacte et l'écrivain.
    #[error("détail d'image absent de la base (piste {track}, image {idx})")]
    MissingFrameRow { track: u16, idx: u32 },
    /// Recherche plein texte indisponible dans la SQLite embarquée.
    #[error("recherche plein texte indisponible")]
    SearchUnavailable,
    /// Vidage de l'espace de travail refusé : une base ou un cache de l'instance est ouvert
    /// (message `store-workspace-busy`).
    #[error("espace de travail occupé : une base est ouverte")]
    Busy,
    /// Borne de l'espace de travail atteinte (réglage `workspace.max_size_mib`, message
    /// `store-workspace-full`) : un segment plus gros que la place libérable n'est pas mis en cache.
    #[error("espace de travail plein")]
    WorkspaceFull,
}
