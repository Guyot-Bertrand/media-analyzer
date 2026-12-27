//! Jeux de paramètres vidéo (D3 de M4) : table `param_sets`, une ligne par changement de contenu
//! d'un jeu (octets du jeu, entrée d'index qui le porte).
//!
//! « En vigueur à l'image N » : pour chaque `(genre, identifiant)`, la ligne de plus grand
//! `serial` dont l'image est ≤ N, plus les lignes qu'elle cite par `dep` (et celles-ci à leur
//! tour) : un PPS est relu avec le SPS qui était en vigueur à sa réception, même redéfini depuis.
//! `dep` est absent quand le PPS est arrivé avant son SPS (dépendances vérifiées à l'activation).

use ma_core::ParamKind;
use rusqlite::{Connection, Row, Transaction, params};

/// Ligne de `param_sets`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamSetRow {
    pub track: u32,
    /// Rang d'apparition du changement, croissant avec l'image sur une piste.
    pub serial: u32,
    pub kind: ParamKind,
    pub id: u8,
    /// `serial` du jeu dont celui-ci dépend (SPS d'un PPS, VPS d'un SPS) ; `None` s'il était
    /// absent à la réception.
    pub dep: Option<u32>,
    /// Entrée d'index qui porte le jeu.
    pub decode_idx: u32,
    /// Octet du fichier (TS : octet 0x47 du paquet).
    pub offset: u64,
    pub bytes: Vec<u8>,
}

const COLUMNS: &str = "track, serial, kind, id, dep, decode_idx, offset, bytes";

/// Écrit `rows` (une ligne existante de même `(track, serial)` est remplacée).
pub(crate) fn insert(tx: &Transaction<'_>, rows: &[ParamSetRow]) -> rusqlite::Result<()> {
    let mut st = tx.prepare_cached(&format!(
        "INSERT OR REPLACE INTO param_sets({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)"
    ))?;
    for r in rows {
        st.execute(params![
            r.track,
            r.serial,
            r.kind.code(),
            r.id,
            r.dep,
            r.decode_idx,
            r.offset,
            r.bytes
        ])?;
    }
    Ok(())
}

fn read_row(r: &Row<'_>) -> rusqlite::Result<ParamSetRow> {
    let code: u8 = r.get(2)?;
    Ok(ParamSetRow {
        track: r.get(0)?,
        serial: r.get(1)?,
        kind: ParamKind::from_code(code)
            .ok_or(rusqlite::Error::IntegralValueOutOfRange(2, i64::from(code)))?,
        id: r.get(3)?,
        dep: r.get(4)?,
        decode_idx: r.get(5)?,
        offset: r.get(6)?,
        bytes: r.get(7)?,
    })
}

/// Jeux en vigueur à l'image `decode_idx` de la piste `track`, triés par `serial`.
pub(crate) fn at(
    c: &Connection,
    track: u32,
    decode_idx: u32,
) -> rusqlite::Result<Vec<ParamSetRow>> {
    let mut st = c.prepare_cached(&format!(
        "WITH RECURSIVE wanted(serial) AS (
             SELECT max(serial) FROM param_sets
              WHERE track = ?1 AND decode_idx <= ?2 GROUP BY kind, id
             UNION
             SELECT p.dep FROM param_sets p JOIN wanted w ON p.serial = w.serial
              WHERE p.track = ?1 AND p.dep IS NOT NULL)
         SELECT {COLUMNS} FROM param_sets
          WHERE track = ?1 AND serial IN (SELECT serial FROM wanted) ORDER BY serial"
    ))?;
    st.query_map(params![track, decode_idx], read_row)?
        .collect()
}

/// Lignes de la piste `track` de `serial` supérieur à `after` (toutes sans lui), par `serial`, au
/// plus `limit`.
pub(crate) fn all(
    c: &Connection,
    track: u32,
    after: Option<u64>,
    limit: u32,
) -> rusqlite::Result<Vec<ParamSetRow>> {
    let after = after.map_or(-1, |a| i64::try_from(a).unwrap_or(i64::MAX));
    let mut st = c.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM param_sets WHERE track = ?1 AND serial > ?2
          ORDER BY serial LIMIT ?3"
    ))?;
    st.query_map(params![track, after, limit], read_row)?
        .collect()
}

/// Lignes d'une entrée rendues au plus par [`crate::Store::param_sets_for`] (les premières, par
/// `serial` ; au-delà, [`ParamSetsFor::truncated`]). Une entrée réelle en porte quelques-unes ; une
/// AU H.264 peut en principe redéfinir ses 32 SPS et 256 PPS. La borne garde un flux hostile (des
/// milliers de jeux de 64 Kio dans une entrée) loin d'une lecture de plusieurs centaines de Mo : au
/// plus 32 Mio.
pub const MAX_OWN_SETS: usize = 512;

/// Jeux d'une entrée, séparés (D10 de M5) : [`ParamSetsFor::before`], en vigueur à l'entrée
/// précédente, et [`ParamSetsFor::own`], portés par l'entrée elle-même.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParamSetsFor {
    /// En vigueur à l'entrée N − 1 (vide pour N = 0), avec leurs dépendances.
    pub before: Vec<ParamSetRow>,
    /// Portées par l'entrée N, par `serial` ; les [`MAX_OWN_SETS`] premières.
    pub own: Vec<ParamSetRow>,
    /// L'entrée porte plus de [`MAX_OWN_SETS`] lignes : `own` n'en a qu'une partie, et les jeux
    /// en vigueur à sa fin ne peuvent pas être dits (jamais un jeu périmé montré sans le dire).
    pub truncated: bool,
}

/// Jeux de l'entrée `decode_idx` de la piste `track` ([`ParamSetsFor`]).
pub(crate) fn split_at(
    c: &Connection,
    track: u32,
    decode_idx: u32,
) -> rusqlite::Result<ParamSetsFor> {
    let before = match decode_idx.checked_sub(1) {
        Some(prev) => at(c, track, prev)?,
        None => Vec::new(),
    };
    let mut st = c.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM param_sets WHERE track = ?1 AND decode_idx = ?2
          ORDER BY serial LIMIT ?3"
    ))?;
    // Une de plus : sa présence dit la coupe.
    let limit = i64::try_from(MAX_OWN_SETS + 1).unwrap_or(i64::MAX);
    let mut own: Vec<ParamSetRow> = st
        .query_map(params![track, decode_idx, limit], read_row)?
        .collect::<rusqlite::Result<_>>()?;
    let truncated = own.len() > MAX_OWN_SETS;
    own.truncate(MAX_OWN_SETS);
    Ok(ParamSetsFor {
        before,
        own,
        truncated,
    })
}
