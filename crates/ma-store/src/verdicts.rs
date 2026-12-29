//! Verdicts de la conformité vidéo (M8e) : ce que les règles ont constaté sur chaque fait de
//! chaque séquence d'une piste, et les règles qui n'ont pas pu être jugées.
//!
//! - `verdicts` : une ligne par `(run, track, seq, fact, rule)`, « aucun fait » valant `-1` ;
//!   `severity` est la pire gravité constatée, `count` toutes les occurrences, `first_message` le
//!   `seq` du premier message **enregistré** de la ligne (`NULL` s'il est en sourdine, ou si la
//!   ligne n'en a pas). Un verdict ne dépend donc jamais de la sourdine du rapport ;
//!   `messages` compte ceux de la ligne, enregistrés ou en sourdine ;
//! - `measured` : une ligne par `(run, track, seq)` dont une valeur a été mesurée ;
//! - `unjudged` : une ligne par `(run, track, seq, rule, why)`. Une règle qui y est et qui n'a pas
//!   de verdict n'est **pas** tenue pour autant.
//!
//! Un verdict part dans le lot du message qu'il cite ([`crate::StoreSink::push_with`]) : seul
//! l'écrivain connaît le `seq` du message.

use ma_core::Severity;
use ma_core::facts::FactId;
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};

use crate::curves::{NewEpisode, insert_episodes};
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
    /// Messages, enregistrés ou en sourdine.
    pub messages: u64,
    /// `seq` de son 1er message enregistré ; `None` : tous en sourdine.
    pub first_message: Option<u64>,
}

/// Valeurs mesurées dans une séquence ; `None` : pas mesurable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MeasuredRow {
    /// Rang de la séquence.
    pub seq: u32,
    /// Débit le plus haut sur une seconde, en bits par seconde.
    pub max_bps: Option<u64>,
    /// Intervalles entre points d'accès, en 90 kHz : le plus long, la moyenne.
    pub rap_max: Option<u64>,
    pub rap_mean: Option<u64>,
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
    /// Avec leur piste.
    pub measured: Vec<(u32, MeasuredRow)>,
    /// Épisodes d'une analyse par piste, chacun avec le rang de son message dans le lot.
    pub episodes: Vec<(usize, NewEpisode)>,
}

impl VerdictBatch {
    pub fn is_empty(&self) -> bool {
        self.longest() == 0
    }

    /// Longueur de sa plus longue liste.
    pub fn longest(&self) -> usize {
        let verdicts = self.verdicts.len().max(self.unjudged.len());
        verdicts.max(self.measured.len()).max(self.episodes.len())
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
        "INSERT INTO verdicts(run, track, seq, fact, rule, severity, count, messages, first_message)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(run, track, seq, fact, rule) DO UPDATE SET
             severity = min(severity, excluded.severity),
             count = count + excluded.count,
             messages = messages + excluded.messages,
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
            i64::from(message.is_some()),
            message.and_then(|i| seqs.get(i).copied().flatten()),
        ])?;
    }
    let mut st = tx.prepare_cached(
        "INSERT OR IGNORE INTO unjudged(run, track, seq, rule, why) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for u in &batch.unjudged {
        st.execute(params![run, u.track, u.seq, u.rule, u.why])?;
    }
    let mut st = tx.prepare_cached(
        "INSERT INTO measured(run, track, seq, max_bps, rap_max, rap_mean)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(run, track, seq) DO UPDATE SET
             max_bps = coalesce(excluded.max_bps, max_bps),
             rap_max = coalesce(excluded.rap_max, rap_max),
             rap_mean = coalesce(excluded.rap_mean, rap_mean)",
    )?;
    for (track, m) in &batch.measured {
        st.execute(params![run, track, m.seq, m.max_bps, m.rap_max, m.rap_mean])?;
    }
    let episodes = insert_episodes(tx, run, &batch.episodes, seqs)?;
    Ok(episodes + (batch.verdicts.len() + batch.unjudged.len() + batch.measured.len()) as u64)
}

/// Ce que l'analyse a conclu d'une séquence ([`crate::Store::sequence_results`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SequenceResults {
    pub verdicts: Vec<VerdictRow>,
    pub unjudged: Vec<UnjudgedRow>,
    pub measured: Option<MeasuredRow>,
}

/// Résultats de la séquence `seq` de la piste, dans la même transaction que la ligne de l'analyse : `None`
/// si elle a été remplacée.
pub(crate) fn of_sequence(
    c: &Connection,
    run: RunId,
    (track, seq): (u32, u32),
) -> rusqlite::Result<Option<SequenceResults>> {
    if !c
        .prepare_cached("SELECT 1 FROM runs WHERE run = ?1")?
        .exists([run])?
    {
        return Ok(None);
    }
    Ok(Some(SequenceResults {
        verdicts: verdict_rows(c, run, track, Some(seq))?,
        unjudged: unjudged_rows(c, run, track, Some(seq))?,
        measured: measured(c, run, (track, seq))?,
    }))
}

/// Verdicts de la piste, par séquence, fait (« aucun » d'abord) et règle.
pub(crate) fn verdicts(
    c: &Connection,
    run: RunId,
    track: u32,
) -> rusqlite::Result<Vec<VerdictRow>> {
    verdict_rows(c, run, track, None)
}

/// Les mêmes, de la séquence `seq` seule si elle est donnée (clé primaire).
fn verdict_rows(
    c: &Connection,
    run: RunId,
    track: u32,
    seq: Option<u32>,
) -> rusqlite::Result<Vec<VerdictRow>> {
    let sql = if seq.is_some() {
        "SELECT seq, fact, rule, severity, count, messages, first_message FROM verdicts
         WHERE run = ?1 AND track = ?2 AND seq = ?3 ORDER BY seq, fact, rule"
    } else {
        "SELECT seq, fact, rule, severity, count, messages, first_message FROM verdicts
         WHERE run = ?1 AND track = ?2 ORDER BY seq, fact, rule"
    };
    let args = [Some(run), Some(track), seq].into_iter().flatten();
    c.prepare_cached(sql)?
        .query_map(params_from_iter(args), |r| {
            let code: i64 = r.get(1)?;
            let severity: i64 = r.get(3)?;
            Ok(VerdictRow {
                seq: r.get(0)?,
                fact: u8::try_from(code).ok().and_then(FactId::from_code),
                rule: r.get(2)?,
                severity: severity_of(severity)
                    .ok_or(rusqlite::Error::IntegralValueOutOfRange(3, severity))?,
                count: r.get(4)?,
                messages: r.get(5)?,
                first_message: r.get(6)?,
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
    unjudged_rows(c, run, track, None)
}

/// Les mêmes, de la séquence `seq` seule si elle est donnée (clé primaire).
fn unjudged_rows(
    c: &Connection,
    run: RunId,
    track: u32,
    seq: Option<u32>,
) -> rusqlite::Result<Vec<UnjudgedRow>> {
    let sql = if seq.is_some() {
        "SELECT seq, rule, why FROM unjudged
         WHERE run = ?1 AND track = ?2 AND seq = ?3 ORDER BY seq, rule, why"
    } else {
        "SELECT seq, rule, why FROM unjudged
         WHERE run = ?1 AND track = ?2 ORDER BY seq, rule, why"
    };
    let args = [Some(run), Some(track), seq].into_iter().flatten();
    c.prepare_cached(sql)?
        .query_map(params_from_iter(args), |r| {
            Ok(UnjudgedRow {
                seq: r.get(0)?,
                rule: r.get(1)?,
                why: r.get(2)?,
            })
        })?
        .collect()
}

/// Valeurs mesurées de la séquence `seq` de la piste.
pub(crate) fn measured(
    c: &Connection,
    run: RunId,
    (track, seq): (u32, u32),
) -> rusqlite::Result<Option<MeasuredRow>> {
    c.prepare_cached(
        "SELECT max_bps, rap_max, rap_mean FROM measured
         WHERE run = ?1 AND track = ?2 AND seq = ?3",
    )?
    .query_row([run, track, seq], |r| {
        Ok(MeasuredRow {
            seq,
            max_bps: r.get(0)?,
            rap_max: r.get(1)?,
            rap_mean: r.get(2)?,
        })
    })
    .optional()
}
