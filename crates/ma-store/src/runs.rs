//! Analyses successives (spec M3 §3.3, D4) : une analyse est une passe de contrôles (`Tr`) ou de
//! débits (`Bitrate`) ou de syntaxe vidéo (`Syntax`) dont les résultats portent son identifiant (`run`). L'identifiant 0 désigne
//! les messages de l'indexation, qui ne sont jamais remplacés.
//!
//! - identifiants croissants à partir de 1, uniques tous genres confondus, attribués par
//!   [`crate::Store::begin_run`] ;
//! - table `runs(run, kind, config, status, bytes_done, bytes_total)` : une ligne par analyse
//!   courante de chaque genre ;
//! - **remplacement au lancement** : `begin_run` est une commande ordonnée de l'écrivain ; dans
//!   la même transaction, elle enregistre l'analyse et supprime les lignes de l'analyse
//!   précédente du même genre dans chaque table de [`RUN_TABLES`] (et sa ligne de `runs`) ;
//! - **lots périmés jetés** : l'écrivain tient l'analyse courante de chaque genre
//!   ([`LiveRuns`]) et jette tout lot d'une analyse qui ne l'est plus (ou ne l'a jamais été) ;
//! - deux `begin_run` concurrents du même genre : le plus grand identifiant l'emporte, quel que
//!   soit l'ordre d'arrivée à l'écrivain (un `begin_run` plus ancien que l'analyse courante est
//!   lui-même périmé : il n'écrit rien) ;
//! - une analyse interrompue garde ses résultats partiels et son état `Cancelled` ou `Failed`
//!   ([`crate::Store::end_run`]) jusqu'au lancement suivant de son genre.

use rusqlite::{Connection, OptionalExtension, Transaction, params};

/// Identifiant d'une analyse ; 0 : messages de l'indexation.
pub type RunId = u32;

/// Genre d'une analyse : une seule analyse courante par genre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunKind {
    /// Contrôles TR 101 290.
    Tr,
    /// Débits par PID.
    Bitrate,
    /// Syntaxe vidéo (H.264, HEVC, MPEG-2) : contrôles de l'indexation en niveau complet ou
    /// contrôle à la demande ; une nouvelle analyse remplace la précédente.
    Syntax,
    /// Contrôle du manifeste OTT ouvert : messages recopiés au fil de l'eau par l'état de
    /// manifeste du moteur (le contrôle tourne hors de la base, rattaché au manifeste) ; « en
    /// cours » tant que le contrôle tourne.
    Manifest,
}

/// État d'une analyse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    Running,
    Complete,
    /// Annulée : résultats partiels gardés.
    Cancelled,
    /// Interrompue sur erreur (lecture, base) : résultats partiels gardés.
    Failed,
}

/// Ligne de `runs` : analyse courante d'un genre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunInfo {
    pub run: RunId,
    pub kind: RunKind,
    /// Réglages de l'analyse, sérialisés par l'appelant.
    pub config: String,
    pub status: RunStatus,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

/// Tables qui portent la colonne `run`, vidées des lignes d'une analyse remplacée. Chaque table
/// de résultats d'une analyse s'ajoute ici.
pub(crate) const RUN_TABLES: &[&str] = &[
    "messages",
    "message_counts",
    "message_marks",
    "tr_states",
    "tr_summary",
    "tr_hist",
    "tr_pcr_info",
    "br_slices",
    "br_slice_pos",
    "br_totals",
    "br_timing",
    "verdicts",
    "unjudged",
    "measured",
];

impl RunKind {
    /// Rang du genre (tableaux d'analyses courantes).
    pub(crate) fn slot(self) -> usize {
        match self {
            RunKind::Tr => 0,
            RunKind::Bitrate => 1,
            RunKind::Syntax => 2,
            RunKind::Manifest => 3,
        }
    }

    fn code(self) -> i64 {
        match self {
            RunKind::Tr => 0,
            RunKind::Bitrate => 1,
            RunKind::Syntax => 2,
            RunKind::Manifest => 3,
        }
    }
}

impl RunStatus {
    fn code(self) -> i64 {
        match self {
            RunStatus::Running => 0,
            RunStatus::Complete => 1,
            RunStatus::Cancelled => 2,
            RunStatus::Failed => 3,
        }
    }

    fn of(code: i64) -> Option<RunStatus> {
        Some(match code {
            0 => RunStatus::Running,
            1 => RunStatus::Complete,
            2 => RunStatus::Cancelled,
            3 => RunStatus::Failed,
            _ => return None,
        })
    }
}

/// Analyses courantes, tenues par l'écrivain (0 : aucune pour ce genre).
#[derive(Debug, Default)]
pub(crate) struct LiveRuns {
    current: [RunId; 4],
}

impl LiveRuns {
    /// Vrai si les lots de `run` sont à écrire : indexation, ou analyse courante d'un genre.
    pub(crate) fn is_live(&self, run: RunId) -> bool {
        run == 0 || self.current.contains(&run)
    }

    /// Vrai si `run` est l'analyse courante du genre `kind` : seuls lots TR et de débits écrits
    /// (jamais sous l'indexation, 0, ni sous l'analyse de l'autre genre).
    pub(crate) fn is_live_as(&self, run: RunId, kind: RunKind) -> bool {
        run != 0 && self.current[kind.slot()] == run
    }

    /// Commence `run` du genre `kind` ; rend l'analyse remplacée (0 : aucune), ou `None` si
    /// `run` est plus ancienne que l'analyse courante (commencement périmé, sans effet).
    pub(crate) fn begin(&mut self, kind: RunKind, run: RunId) -> Option<RunId> {
        let cur = &mut self.current[kind.slot()];
        if run <= *cur {
            return None;
        }
        Some(std::mem::replace(cur, run))
    }
}

/// Enregistre l'analyse `run` et supprime les lignes de l'analyse remplacée `prev` (0 : aucune).
pub(crate) fn begin(
    tx: &Transaction<'_>,
    kind: RunKind,
    run: RunId,
    prev: RunId,
    config: &str,
    bytes_total: u64,
) -> rusqlite::Result<()> {
    if prev != 0 {
        for table in RUN_TABLES.iter().chain(&["runs"]) {
            tx.prepare_cached(&format!("DELETE FROM {table} WHERE run = ?1"))?
                .execute([prev])?;
        }
    }
    tx.prepare_cached(
        "INSERT INTO runs(run, kind, config, status, bytes_done, bytes_total)
         VALUES (?1, ?2, ?3, ?4, 0, ?5)",
    )?
    .execute(params![
        run,
        kind.code(),
        config,
        RunStatus::Running.code(),
        bytes_total
    ])?;
    Ok(())
}

/// Avancement de `run` (sans effet si la ligne n'existe plus).
pub(crate) fn set_progress(
    tx: &Transaction<'_>,
    run: RunId,
    bytes_done: u64,
) -> rusqlite::Result<()> {
    tx.prepare_cached("UPDATE runs SET bytes_done = ?2 WHERE run = ?1")?
        .execute(params![run, bytes_done])?;
    Ok(())
}

/// État de `run` (sans effet si la ligne n'existe plus).
pub(crate) fn end(tx: &Transaction<'_>, run: RunId, status: RunStatus) -> rusqlite::Result<()> {
    tx.prepare_cached("UPDATE runs SET status = ?2 WHERE run = ?1")?
        .execute(params![run, status.code()])?;
    Ok(())
}

/// Analyse courante validée du genre `kind`.
pub(crate) fn info(c: &Connection, kind: RunKind) -> rusqlite::Result<Option<RunInfo>> {
    c.prepare_cached(
        "SELECT run, config, status, bytes_done, bytes_total FROM runs WHERE kind = ?1
         ORDER BY run DESC LIMIT 1",
    )?
    .query_row([kind.code()], |r| {
        Ok(RunInfo {
            run: r.get(0)?,
            kind,
            config: r.get(1)?,
            status: RunStatus::of(r.get(2)?).ok_or_else(|| {
                rusqlite::Error::FromSqlConversionFailure(
                    2,
                    rusqlite::types::Type::Integer,
                    "état d'analyse invalide".into(),
                )
            })?,
            bytes_done: r.get(3)?,
            bytes_total: r.get(4)?,
        })
    })
    .optional()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_runs_follow_the_latest_begin() {
        let mut l = LiveRuns::default();
        assert!(l.is_live(0));
        assert!(!l.is_live(1));
        assert_eq!(l.begin(RunKind::Tr, 1), Some(0));
        assert_eq!(l.begin(RunKind::Bitrate, 2), Some(0));
        assert!(l.is_live(1) && l.is_live(2));
        // Deux commencements concurrents arrivés à l'envers : le plus récent l'emporte.
        assert_eq!(l.begin(RunKind::Tr, 4), Some(1));
        assert_eq!(l.begin(RunKind::Tr, 3), None);
        assert!(l.is_live(4) && !l.is_live(3) && !l.is_live(1));
        // Lots TR et de débits : analyse courante de leur genre seulement.
        assert!(l.is_live_as(4, RunKind::Tr) && l.is_live_as(2, RunKind::Bitrate));
        assert!(!l.is_live_as(0, RunKind::Tr) && !l.is_live_as(0, RunKind::Bitrate));
        assert!(!l.is_live_as(2, RunKind::Tr) && !l.is_live_as(4, RunKind::Bitrate));
        assert!(!l.is_live_as(1, RunKind::Tr));
        // Contrôle du manifeste : 4e emplacement, indépendant des autres.
        assert_eq!(l.begin(RunKind::Manifest, 5), Some(0));
        assert!(l.is_live(5) && l.is_live_as(5, RunKind::Manifest));
        assert!(l.is_live(4) && l.is_live(2));
        assert_eq!(RunKind::Manifest.code(), 3);
    }

    #[test]
    fn status_codes_roundtrip() {
        for s in [
            RunStatus::Running,
            RunStatus::Complete,
            RunStatus::Cancelled,
            RunStatus::Failed,
        ] {
            assert_eq!(RunStatus::of(s.code()), Some(s));
        }
        assert_eq!(RunStatus::of(9), None);
    }

    #[test]
    fn bad_status_is_an_error() {
        let c = Connection::open_in_memory().unwrap();
        crate::schema::create(&c).unwrap();
        c.execute(
            "INSERT INTO runs(run, kind, config, status, bytes_done, bytes_total)
             VALUES (1, 0, '', 9, 0, 0)",
            [],
        )
        .unwrap();
        assert!(info(&c, RunKind::Tr).is_err());
        assert_eq!(info(&c, RunKind::Bitrate).unwrap(), None);
    }
}
