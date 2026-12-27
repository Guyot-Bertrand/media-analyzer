//! Verdicts de la conformité vidéo (M8e) : ce que les règles ont constaté sur chaque fait de
//! chaque séquence d'une piste, et les règles qui n'ont pas pu être jugées.
//!
//! - `verdicts` : une ligne par `(run, track, seq, fact, rule)`, « aucun fait » valant `-1` ;
//!   `severity` est la pire gravité constatée, `count` toutes les occurrences, `first_message` le
//!   `seq` du premier message **enregistré** de la ligne (`NULL` s'il est en sourdine, ou si la
//!   ligne n'en a pas). Un verdict ne dépend donc jamais de la sourdine du rapport ;
//! - `unjudged` : une ligne par `(run, track, seq, rule, why)`. Une règle qui y est et qui n'a pas
//!   de verdict n'est **pas** tenue pour autant.
//!
//! Un verdict part dans le lot du message qu'il cite ([`crate::StoreSink::push_with`]) : seul
//! l'écrivain connaît le `seq` du message.

use ma_core::Severity;
use ma_core::facts::FactId;
use rusqlite::{Connection, Transaction, params};

use crate::report::{severity_code, severity_of};
use crate::runs::RunId;

/// Constat à ajouter aux verdicts d'une piste : cumulé avec ceux de la même clé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    pub track: u32,
    /// Rang de la séquence.
    pub seq: u32,
    pub fact: Option<FactId>,
    pub rule: &'static str,
    pub severity: Severity,
    /// Occurrences à ajouter.
    pub count: u64,
}

/// Ce qu'une règle a constaté sur un fait d'une séquence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerdictRow {
    /// Rang de la séquence.
    pub seq: u32,
    /// `None` : la règle ne porte sur aucune ligne de la fiche.
    pub fact: Option<FactId>,
    pub rule: String,
    /// La pire de ses constats.
    pub severity: Severity,
    pub count: u64,
    /// `seq` de son 1er message enregistré ; `None` : tous en sourdine.
    pub first_message: Option<u64>,
}

/// Règle non jugée dans une séquence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnjudgedRow {
    /// Rang de la séquence.
    pub seq: u32,
    pub rule: String,
    /// Code de la raison.
    pub why: String,
}

/// Règle non jugée, à écrire.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Unjudged {
    pub track: u32,
    pub seq: u32,
    pub rule: &'static str,
    pub why: &'static str,
}

/// Verdicts d'un lot de messages ; chacun cite au plus un message du lot, par son rang.
#[derive(Debug, Default)]
pub(crate) struct VerdictBatch {
    pub verdicts: Vec<(Option<usize>, Verdict)>,
    pub unjudged: Vec<Unjudged>,
}

impl VerdictBatch {
    pub fn is_empty(&self) -> bool {
        self.verdicts.is_empty() && self.unjudged.is_empty()
    }
}

/// Écrit `batch` ; `seqs` : `seq` de chaque message du lot, `None` s'il est en sourdine.
pub(crate) fn insert(
    tx: &Transaction<'_>,
    run: RunId,
    batch: &VerdictBatch,
    seqs: &[Option<u64>],
) -> rusqlite::Result<u64> {
    let mut st = tx.prepare_cached(
        "INSERT INTO verdicts(run, track, seq, fact, rule, severity, count, first_message)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(run, track, seq, fact, rule) DO UPDATE SET
             severity = min(severity, excluded.severity),
             count = count + excluded.count,
             first_message = coalesce(first_message, excluded.first_message)",
    )?;
    for (message, v) in &batch.verdicts {
        st.execute(params![
            run,
            v.track,
            v.seq,
            v.fact.map_or(-1, |f| i64::from(f.code())),
            v.rule,
            severity_code(v.severity),
            v.count,
            message.and_then(|i| seqs.get(i).copied().flatten()),
        ])?;
    }
    let mut st = tx.prepare_cached(
        "INSERT OR IGNORE INTO unjudged(run, track, seq, rule, why) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for u in &batch.unjudged {
        st.execute(params![run, u.track, u.seq, u.rule, u.why])?;
    }
    Ok((batch.verdicts.len() + batch.unjudged.len()) as u64)
}

/// Verdicts de la piste, par séquence, fait (« aucun » d'abord) et règle.
pub(crate) fn verdicts(
    c: &Connection,
    run: RunId,
    track: u32,
) -> rusqlite::Result<Vec<VerdictRow>> {
    c.prepare_cached(
        "SELECT seq, fact, rule, severity, count, first_message FROM verdicts
         WHERE run = ?1 AND track = ?2 ORDER BY seq, fact, rule",
    )?
    .query_map([run, track], |r| {
        let code: i64 = r.get(1)?;
        let severity: i64 = r.get(3)?;
        Ok(VerdictRow {
            seq: r.get(0)?,
            fact: u8::try_from(code).ok().and_then(FactId::from_code),
            rule: r.get(2)?,
            severity: severity_of(severity)
                .ok_or(rusqlite::Error::IntegralValueOutOfRange(3, severity))?,
            count: r.get(4)?,
            first_message: r.get(5)?,
        })
    })?
    .collect()
}

/// Règles non jugées de la piste, par séquence, règle et raison.
pub(crate) fn unjudged(
    c: &Connection,
    run: RunId,
    track: u32,
) -> rusqlite::Result<Vec<UnjudgedRow>> {
    c.prepare_cached(
        "SELECT seq, rule, why FROM unjudged
         WHERE run = ?1 AND track = ?2 ORDER BY seq, rule, why",
    )?
    .query_map([run, track], |r| {
        Ok(UnjudgedRow {
            seq: r.get(0)?,
            rule: r.get(1)?,
            why: r.get(2)?,
        })
    })?
    .collect()
}
