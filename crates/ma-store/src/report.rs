//! Rapport en base (spec M2b §3.1, RPT.SCALE.01) : messages, mise en sourdine, groupes,
//! pagination par curseur, compteurs.
//!
//! - `messages` : un message enregistré par ligne, `seq` (rowid) croissant `0, 1, 2…` dans
//!   l'ordre d'arrivée à l'écrivain, **avec des trous** : les messages d'une analyse remplacée
//!   sont supprimés (`runs.rs`) ; `run` : analyse du message (0 : indexation) ; paramètres
//!   sérialisés dans `params` (texte) ; position TR 101 290 (`packet`, `program`, `arrival`) et
//!   cause (`cause_ind` : code de l'indicateur, `cause_packet`), toutes deux présentes ou absentes ;
//! - `message_counts` : compteurs par `(run, id, pid, severity, family, sub_family)` (en pratique
//!   une ligne par clé de sourdine), « aucun PID » valant `-1` : `stored` (enregistrés), `total`
//!   (toutes les occurrences), `first_seq` (`seq` du premier message **enregistré** de la ligne,
//!   `NULL` tant qu'aucun ne l'est : jamais celui d'un autre message), `first_occ` (rang de la
//!   première occurrence parmi toutes les occurrences, enregistrées ou non : ordre des groupes).
//!   Un groupe `(id, pid)` est la somme de ses lignes, toutes analyses confondues ; les compteurs
//!   et les groupes restent exacts sous un filtre de gravité, de famille ou de sous-famille.
//!
//! Index de `messages` : `seq` (rowid), `(id, pid)`, `severity`, `pid`, `run`. Un filtre de famille ou
//! de sous-famille **seul** n'a pas d'index : une page parcourt la table par `seq` jusqu'à
//! trouver `limit` messages, donc toute la table si la (sous-)famille est rare ou absente ; de
//! même pour `messages_at` sous un tel filtre (`OFFSET` sur la table). Les familles sont 5 et
//! couvrent en pratique de grandes parts du rapport ; un index de sous-famille sera ajouté si
//! l'interface (M6) filtre souvent sur une sous-famille rare. Les `seq` n'étant pas denses,
//! `messages_at` cherche la ligne par `OFFSET` même sans filtre (parcours de la table par `seq`).
//!
//! Sourdine (D3 de M2b, D2 de M3) : clé `(run, id, pid)`, « aucun PID » comptant comme une
//! valeur. Au-delà de `mute_after` messages enregistrés pour une clé, les suivants ne sont plus
//! enregistrés, seul `total` augmente. Les compteurs sont tenus par l'écrivain (cartes en
//! mémoire, une entrée par clé) et écrits dans `message_counts` à chaque transaction ; les
//! entrées d'une analyse remplacée sont oubliées ([`ReportWriter::forget_run`]).

use std::collections::HashMap;
use std::sync::Arc;

use ma_core::{Cause, CauseKind, Family, Indicator, Message, MessageSink, Param, Severity};
use rusqlite::types::Value;
use rusqlite::{Connection, Row, Transaction, params, params_from_iter};

use crate::error::StoreError;
use crate::runs::RunId;
use crate::search;
use crate::store::{Store, StoredMessage, TextRenderer};

/// Messages par lot envoyé à l'écrivain par [`StoreSink`].
pub const MESSAGE_BATCH: usize = 1_024;

/// Filtre du rapport : chaque liste vide ne filtre pas ; les critères se combinent par ET, les
/// valeurs d'une même liste par OU. `text` : recherche plein texte (mots en préfixe, par ET).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MessageFilter {
    pub severities: Vec<Severity>,
    pub families: Vec<Family>,
    pub sub_families: Vec<String>,
    pub pids: Vec<u16>,
    pub ids: Vec<String>,
    pub text: Option<String>,
}

/// Point de départ d'une page (curseur sur `seq`, sans `OFFSET`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageFrom {
    /// Premiers messages.
    Start,
    /// Derniers messages.
    End,
    /// Messages de `seq` strictement supérieur.
    After(u64),
    /// Messages de `seq` strictement inférieur (les plus proches).
    Before(u64),
}

/// Compteurs du rapport sous un filtre : `errors`, `warnings`, `infos` comptent les messages
/// enregistrés ; `muted` les occurrences non enregistrées (sourdine) des clés retenues. Avec une
/// recherche plein texte, `muted` vaut 0 (un message non enregistré n'a pas de texte). Calculés
/// depuis `message_counts` (sans recherche) : aucun parcours des messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MessageCounts {
    pub errors: u64,
    pub warnings: u64,
    pub infos: u64,
    pub muted: u64,
}

/// Groupe de messages d'une même clé `(id, pid)` (RPT.GROUP.01) : gravité et famille de sa
/// première occurrence retenue par le filtre. `first_seq` : `seq` du premier message enregistré
/// du groupe (où naviguer), `None` si tous ses messages sont en sourdine. Les groupes sont rendus
/// dans l'ordre de leur première occurrence. Avec une recherche plein texte, `stored == total` =
/// messages enregistrés qui correspondent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageGroup {
    pub id: String,
    pub pid: Option<u16>,
    pub severity: Severity,
    pub family: Family,
    pub stored: u64,
    pub total: u64,
    pub first_seq: Option<u64>,
}

/// Puits de messages du magasin pour l'analyse `run` (0 : indexation) : lots de
/// [`MESSAGE_BATCH`] envoyés à l'écrivain (l'envoi peut bloquer : file bornée), jetés par
/// l'écrivain si l'analyse n'est plus courante. `Drop` envoie le reste sans attendre sa validation ; une erreur
/// d'envoi est gardée par le magasin et rendue par [`StoreSink::flush`] ou [`Store::flush`].
pub struct StoreSink {
    store: Arc<Store>,
    run: RunId,
    batch: Vec<Message>,
}

impl std::fmt::Debug for StoreSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreSink")
            .field("run", &self.run)
            .field("pending", &self.batch.len())
            .finish_non_exhaustive()
    }
}

impl StoreSink {
    pub(crate) fn new(store: Arc<Store>, run: RunId) -> StoreSink {
        StoreSink {
            store,
            run,
            batch: Vec::with_capacity(MESSAGE_BATCH),
        }
    }

    fn send(&mut self) -> Result<(), StoreError> {
        if self.batch.is_empty() {
            return Ok(());
        }
        let batch = std::mem::replace(&mut self.batch, Vec::with_capacity(MESSAGE_BATCH));
        self.store.put_messages(self.run, batch)
    }

    /// Envoie le lot en cours et attend la validation de tout ce qui a été envoyé.
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn flush(&mut self) -> Result<(), StoreError> {
        self.send()?;
        self.store.flush()
    }
}

impl StoreSink {
    /// Abandonne le lot en cours sans l'envoyer (analyse remplacée : rien ne doit plus partir).
    pub fn discard(mut self) {
        self.batch.clear();
    }
}

impl MessageSink for StoreSink {
    fn push(&mut self, m: Message) {
        self.batch.push(m);
        if self.batch.len() >= MESSAGE_BATCH {
            // Erreur gardée par le magasin (écrivain arrêté, base supprimée).
            let _ = self.send();
        }
    }
}

impl Drop for StoreSink {
    fn drop(&mut self) {
        let _ = self.send();
    }
}

fn severity_code(s: Severity) -> i64 {
    match s {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
    }
}

fn severity_of(code: i64) -> Option<Severity> {
    Some(match code {
        0 => Severity::Error,
        1 => Severity::Warning,
        2 => Severity::Info,
        _ => return None,
    })
}

fn family_code(f: Family) -> i64 {
    match f {
        Family::File => 0,
        Family::Transport => 1,
        Family::Video => 2,
        Family::Decode => 3,
        Family::Tr101290 => 4,
        Family::Syntax => 5,
    }
}

fn family_of(code: i64) -> Option<Family> {
    Some(match code {
        0 => Family::File,
        1 => Family::Transport,
        2 => Family::Video,
        3 => Family::Decode,
        4 => Family::Tr101290,
        5 => Family::Syntax,
        _ => return None,
    })
}

/// Valeur de `pid` dans `message_counts` : « aucun » vaut -1.
fn pid_key(pid: Option<u16>) -> i64 {
    pid.map_or(-1, i64::from)
}

/// Sérialise les paramètres : pour chacun, `<genre><longueur du nom>:<nom><longueur>:<valeur>`
/// (genre `i`, `u`, `p`, `t` ; longueurs en octets), concaténés.
pub(crate) fn encode_params<'a>(params: impl IntoIterator<Item = (&'a str, &'a Param)>) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for (name, v) in params {
        let (kind, value) = match v {
            Param::Int(n) => ('i', n.to_string()),
            Param::UInt(n) => ('u', n.to_string()),
            Param::Pid(p) => ('p', p.to_string()),
            Param::Text(t) => ('t', t.clone()),
        };
        let _ = write!(out, "{kind}{}:{name}{}:{value}", name.len(), value.len());
    }
    out
}

/// Lit `<longueur>:<texte>` en tête de `s` ; rend le texte et la suite.
fn take_counted(s: &str) -> Option<(&str, &str)> {
    let (len, rest) = s.split_once(':')?;
    let len: usize = len.parse().ok()?;
    Some((rest.get(..len)?, rest.get(len..)?))
}

/// Inverse de [`encode_params`] ; `None` si le texte est mal formé.
pub(crate) fn decode_params(mut s: &str) -> Option<Vec<(String, Param)>> {
    let mut out = Vec::new();
    while let Some(kind) = s.chars().next() {
        let (name, rest) = take_counted(&s[kind.len_utf8()..])?;
        let (value, rest) = take_counted(rest)?;
        let v = match kind {
            'i' => Param::Int(value.parse().ok()?),
            'u' => Param::UInt(value.parse().ok()?),
            'p' => Param::Pid(value.parse().ok()?),
            't' => Param::Text(value.to_owned()),
            _ => return None,
        };
        out.push((name.to_owned(), v));
        s = rest;
    }
    Some(out)
}

/// Colonnes lues par [`read_message`], dans l'ordre.
pub(crate) const MESSAGE_COLUMNS: &str = "seq, id, severity, family, sub_family, offset, pid, \
     decode_idx, params, run, packet, program, arrival, cause_ind, cause_packet";

fn bad_column(col: usize, what: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        col,
        rusqlite::types::Type::Text,
        format!("{what} invalide").into(),
    )
}

/// Valeur de `cause_ind` pour une perte de transport.
const LOSS_CODE: &str = "loss";

/// Cause relue : code de l'indicateur (ou « loss ») et paquet, tous deux présents ou absents.
fn read_cause(r: &Row<'_>) -> rusqlite::Result<Option<Cause>> {
    let ind: Option<String> = r.get(13)?;
    let packet: Option<u64> = r.get(14)?;
    match (ind, packet) {
        (None, None) => Ok(None),
        (Some(code), Some(packet)) => {
            if code == LOSS_CODE {
                return Ok(Some(Cause::loss(packet)));
            }
            let indicator = Indicator::from_code(&code).ok_or_else(|| bad_column(13, "cause"))?;
            Ok(Some(Cause::indicator(indicator, packet)))
        }
        _ => Err(bad_column(13, "cause")),
    }
}

/// Lit un message (colonnes [`MESSAGE_COLUMNS`]).
pub(crate) fn read_message(r: &Row<'_>) -> rusqlite::Result<StoredMessage> {
    let params: String = r.get(8)?;
    Ok(StoredMessage {
        seq: r.get(0)?,
        run: r.get(9)?,
        id: r.get(1)?,
        severity: severity_of(r.get(2)?).ok_or_else(|| bad_column(2, "gravité"))?,
        family: family_of(r.get(3)?).ok_or_else(|| bad_column(3, "famille"))?,
        sub_family: r.get(4)?,
        offset: r.get(5)?,
        pid: r.get(6)?,
        decode_idx: r.get(7)?,
        params: decode_params(&params).ok_or_else(|| bad_column(8, "paramètres"))?,
        packet: r.get(10)?,
        program: r.get(11)?,
        arrival: r.get(12)?,
        cause: read_cause(r)?,
    })
}

/// Message tel qu'il sera relu, pour le rendu du texte de la recherche.
fn to_stored(seq: u64, run: RunId, m: &Message) -> StoredMessage {
    StoredMessage {
        seq,
        run,
        id: m.id.to_owned(),
        severity: m.severity,
        family: m.family,
        sub_family: m.sub_family.to_owned(),
        offset: m.offset,
        pid: m.pid,
        decode_idx: m.decode_idx,
        params: m
            .params
            .iter()
            .map(|(n, v)| ((*n).to_owned(), v.clone()))
            .collect(),
        packet: m.packet,
        program: m.program,
        arrival: m.arrival,
        cause: m.cause,
    }
}

/// Ligne de `message_counts` : `(analyse, id, pid, gravité, famille, sous-famille)`.
type CountKey = (
    RunId,
    &'static str,
    Option<u16>,
    Severity,
    Family,
    &'static str,
);
/// Clé de sourdine : `(analyse, id, pid)`.
type MuteKey = (RunId, &'static str, Option<u16>);

/// Compteurs d'une ligne de `message_counts`, tenus par l'écrivain.
struct KeyCount {
    stored: u64,
    total: u64,
    /// `seq` du premier message enregistré de la ligne.
    first_seq: Option<u64>,
    /// Rang de la première occurrence parmi toutes les occurrences.
    first_occ: u64,
    /// Modifié depuis la dernière écriture dans `message_counts`.
    dirty: bool,
}

/// Partie « rapport » de l'écrivain : sourdine, `seq`, compteurs, texte de la recherche.
pub(crate) struct ReportWriter {
    mute_after: Option<u32>,
    renderer: Option<Arc<dyn TextRenderer>>,
    next_seq: u64,
    /// Occurrences reçues (enregistrées ou non).
    occurrences: u64,
    /// Messages enregistrés par clé de sourdine `(run, id, pid)`.
    muting: HashMap<MuteKey, u64>,
    counts: HashMap<CountKey, KeyCount>,
}

impl ReportWriter {
    pub(crate) fn new(mute_after: Option<u32>, renderer: Option<Arc<dyn TextRenderer>>) -> Self {
        ReportWriter {
            mute_after,
            renderer,
            next_seq: 0,
            occurrences: 0,
            muting: HashMap::new(),
            counts: HashMap::new(),
        }
    }

    /// Écrit les messages non mis en sourdine de l'analyse `run` ; rend le nombre de lignes
    /// écrites.
    pub(crate) fn insert(
        &mut self,
        tx: &Transaction<'_>,
        run: RunId,
        msgs: &[Message],
    ) -> rusqlite::Result<u64> {
        let mut st = tx.prepare_cached(
            "INSERT INTO messages(seq, id, severity, family, sub_family, offset, pid, decode_idx,
             params, run, packet, program, arrival, cause_ind, cause_packet)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        )?;
        let mut written = 0;
        for m in msgs {
            let occ = self.occurrences;
            self.occurrences += 1;
            let k = self
                .counts
                .entry((run, m.id, m.pid, m.severity, m.family, m.sub_family))
                .or_insert(KeyCount {
                    stored: 0,
                    total: 0,
                    first_seq: None,
                    first_occ: occ,
                    dirty: true,
                });
            k.total += 1;
            k.dirty = true;
            let kept = self.muting.entry((run, m.id, m.pid)).or_insert(0);
            if self.mute_after.is_some_and(|n| *kept >= u64::from(n)) {
                continue;
            }
            *kept += 1;
            let seq = self.next_seq;
            self.next_seq += 1;
            k.stored += 1;
            k.first_seq.get_or_insert(seq);
            st.execute(params![
                seq,
                m.id,
                severity_code(m.severity),
                family_code(m.family),
                m.sub_family,
                m.offset,
                m.pid,
                m.decode_idx,
                encode_params(m.params.iter().map(|(n, v)| (*n, v))),
                run,
                m.packet,
                m.program,
                m.arrival,
                m.cause.map(|c| match c.kind {
                    CauseKind::Indicator(i) => i.code(),
                    CauseKind::TransportLoss => LOSS_CODE,
                }),
                m.cause.map(|c| c.packet),
            ])?;
            if let Some(r) = &self.renderer {
                search::index(tx, seq, &r.render(&to_stored(seq, run, m)))?;
            }
            written += 1;
        }
        Ok(written)
    }

    /// Écrit les compteurs modifiés (avant la validation de la transaction).
    pub(crate) fn finish(&mut self, tx: &Transaction<'_>) -> rusqlite::Result<()> {
        let mut st = tx.prepare_cached(
            "INSERT OR REPLACE INTO message_counts(run, id, pid, severity, family, sub_family,
             stored, total, first_seq, first_occ)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        for (&(run, id, pid, severity, family, sub_family), k) in &mut self.counts {
            if !k.dirty {
                continue;
            }
            st.execute(params![
                run,
                id,
                pid_key(pid),
                severity_code(severity),
                family_code(family),
                sub_family,
                k.stored,
                k.total,
                k.first_seq,
                k.first_occ,
            ])?;
            k.dirty = false;
        }
        Ok(())
    }

    /// Oublie les compteurs et la sourdine de l'analyse `run`, remplacée (ses lignes sont
    /// supprimées dans la même transaction) : les cartes ne croissent pas d'une réanalyse à
    /// l'autre.
    /// L'indexation (0) n'est jamais remplacée : sans effet.
    pub(crate) fn forget_run(&mut self, run: RunId) {
        if run == 0 {
            return;
        }
        self.counts.retain(|k, _| k.0 != run);
        self.muting.retain(|k, _| k.0 != run);
    }

    /// Change de rendu et reconstruit l'index de la recherche.
    pub(crate) fn rebuild_search(
        &mut self,
        tx: &Transaction<'_>,
        renderer: Arc<dyn TextRenderer>,
    ) -> rusqlite::Result<()> {
        search::rebuild(tx, &renderer)?;
        self.renderer = Some(renderer);
        Ok(())
    }
}

/// Clause `WHERE` d'un filtre et ses arguments (positionnels).
struct Where {
    clauses: Vec<String>,
    args: Vec<Value>,
    /// Recherche plein texte : la requête part de `messages_fts`, jointe à `messages`.
    fts: bool,
}

impl Where {
    /// Filtre `f` ; `fts` : expression FTS5 déjà construite (`None` : pas de recherche). Les
    /// noms de colonnes sont communs à `messages` et `message_counts`.
    fn new(f: &MessageFilter, fts: Option<&str>) -> Where {
        let mut w = Where {
            clauses: Vec::new(),
            args: Vec::new(),
            fts: fts.is_some(),
        };
        w.any(
            "severity",
            f.severities.iter().map(|&s| severity_code(s).into()),
        );
        w.any("family", f.families.iter().map(|&x| family_code(x).into()));
        w.any(
            "sub_family",
            f.sub_families.iter().map(|s| s.clone().into()),
        );
        w.any("pid", f.pids.iter().map(|&p| i64::from(p).into()));
        w.any("id", f.ids.iter().map(|s| s.clone().into()));
        if let Some(q) = fts {
            w.push("messages_fts MATCH ?", q.to_owned().into());
        }
        w
    }

    fn any(&mut self, col: &str, values: impl Iterator<Item = Value>) {
        let before = self.args.len();
        self.args.extend(values);
        let n = self.args.len() - before;
        if n > 0 {
            let marks = vec!["?"; n].join(", ");
            self.clauses.push(format!("{col} IN ({marks})"));
        }
    }

    fn push(&mut self, clause: &str, arg: Value) {
        self.clauses.push(clause.to_owned());
        self.args.push(arg);
    }

    /// Source des lignes de `messages` : avec la recherche, l'index FTS5 est parcouru dans
    /// l'ordre de ses `rowid` (= `seq`), au fil de l'eau, et chaque entrée est jointe à son
    /// message par la clé primaire ; aucun ensemble de correspondances n'est matérialisé.
    fn from(&self) -> &'static str {
        if self.fts {
            "messages_fts JOIN messages ON messages.seq = messages_fts.rowid"
        } else {
            "messages"
        }
    }

    /// Colonne d'ordre et de curseur (`seq`, ou le `rowid` de l'index FTS5 qui lui est égal).
    fn key(&self) -> &'static str {
        if self.fts {
            "messages_fts.rowid"
        } else {
            "seq"
        }
    }

    fn sql(&self) -> String {
        if self.clauses.is_empty() {
            "1".to_owned()
        } else {
            self.clauses.join(" AND ")
        }
    }
}

/// Entier SQLite d'un `u64` (borné à `i64::MAX`).
fn int(v: u64) -> Value {
    Value::Integer(i64::try_from(v).unwrap_or(i64::MAX))
}

fn query_messages(
    c: &Connection,
    sql: &str,
    args: &[Value],
) -> rusqlite::Result<Vec<StoredMessage>> {
    c.prepare_cached(sql)?
        .query_map(params_from_iter(args), read_message)?
        .collect()
}

/// Page de `limit` messages au plus à partir de `from`, par `seq` croissant.
pub(crate) fn messages(
    c: &Connection,
    f: &MessageFilter,
    fts: Option<&str>,
    from: PageFrom,
    limit: u32,
) -> rusqlite::Result<Vec<StoredMessage>> {
    let mut w = Where::new(f, fts);
    let key = w.key();
    let desc = match from {
        PageFrom::Start => false,
        PageFrom::End => true,
        PageFrom::After(s) => {
            w.push(&format!("{key} > ?"), int(s));
            false
        }
        PageFrom::Before(s) => {
            w.push(&format!("{key} < ?"), int(s));
            true
        }
    };
    let order = if desc { "DESC" } else { "ASC" };
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM {} WHERE {} ORDER BY {key} {order} LIMIT ?",
        w.from(),
        w.sql()
    );
    w.args.push(limit.into());
    let mut v = query_messages(c, &sql, &w.args)?;
    if desc {
        v.reverse();
    }
    Ok(v)
}

/// `limit` messages au plus à partir de la ligne `row` (0 = premier message du filtre). Le `seq`
/// de la ligne est trouvé par `OFFSET` (sur un index quand le filtre en a un) : `seq` n'est pas
/// dense, une analyse remplacée y laisse des trous.
pub(crate) fn messages_at(
    c: &Connection,
    f: &MessageFilter,
    fts: Option<&str>,
    row: u64,
    limit: u32,
) -> rusqlite::Result<Vec<StoredMessage>> {
    let w = Where::new(f, fts);
    let (cond, from, key) = (w.sql(), w.from(), w.key());
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM {from} WHERE {cond} AND {key} >= (SELECT {key} FROM {from}
         WHERE {cond} ORDER BY {key} LIMIT 1 OFFSET ?) ORDER BY {key} LIMIT ?"
    );
    let mut args = w.args.clone();
    args.extend(w.args.iter().cloned());
    args.push(int(row));
    args.push(limit.into());
    query_messages(c, &sql, &args)
}

/// Compteurs sous le filtre : depuis `message_counts` sans recherche, depuis `messages` avec.
pub(crate) fn counts(
    c: &Connection,
    f: &MessageFilter,
    fts: Option<&str>,
) -> rusqlite::Result<MessageCounts> {
    let w = Where::new(f, fts);
    let sql = if fts.is_none() {
        format!(
            "SELECT severity, sum(stored), sum(total - stored) FROM message_counts WHERE {}
             GROUP BY severity",
            w.sql()
        )
    } else {
        format!(
            "SELECT severity, count(*), 0 FROM {} WHERE {} GROUP BY severity",
            w.from(),
            w.sql()
        )
    };
    let mut out = MessageCounts::default();
    let mut st = c.prepare_cached(&sql)?;
    let mut rows = st.query(params_from_iter(&w.args))?;
    while let Some(r) = rows.next()? {
        let stored: u64 = r.get(1)?;
        out.muted += r.get::<_, u64>(2)?;
        match severity_of(r.get(0)?) {
            Some(Severity::Error) => out.errors += stored,
            Some(Severity::Warning) => out.warnings += stored,
            Some(Severity::Info) => out.infos += stored,
            None => return Err(bad_column(0, "gravité")),
        }
    }
    Ok(out)
}

fn group_row(r: &Row<'_>) -> rusqlite::Result<MessageGroup> {
    let pid: Option<i64> = r.get(1)?;
    Ok(MessageGroup {
        id: r.get(0)?,
        pid: pid.and_then(|p| u16::try_from(p).ok()),
        severity: severity_of(r.get(2)?).ok_or_else(|| bad_column(2, "gravité"))?,
        family: family_of(r.get(3)?).ok_or_else(|| bad_column(3, "famille"))?,
        stored: r.get(4)?,
        total: r.get(5)?,
        first_seq: r.get(6)?,
    })
}

/// Groupes `(id, pid)` sous le filtre, dans l'ordre de leur première occurrence.
pub(crate) fn groups(
    conn: &Connection,
    filter: &MessageFilter,
    fts: Option<&str>,
) -> rusqlite::Result<Vec<MessageGroup>> {
    let w = Where::new(filter, fts);
    if fts.is_some() {
        // Gravité et famille : celles de la ligne du `min(seq)` (colonnes nues, règle SQLite).
        let sql = format!(
            "SELECT id, pid, severity, family, count(*), count(*), min(seq) FROM {} WHERE {}
             GROUP BY id, pid ORDER BY min(seq)",
            w.from(),
            w.sql()
        );
        return conn
            .prepare_cached(&sql)?
            .query_map(params_from_iter(&w.args), group_row)?
            .collect();
    }
    // Lignes de compteurs (une par clé en pratique) par première occurrence, réunies par clé :
    // la première ligne d'une clé donne gravité et famille du groupe.
    let sql = format!(
        "SELECT id, pid, severity, family, stored, total, first_seq FROM message_counts
         WHERE {} ORDER BY first_occ",
        w.sql()
    );
    let mut out: Vec<MessageGroup> = Vec::new();
    let mut index: HashMap<(String, Option<u16>), usize> = HashMap::new();
    let mut st = conn.prepare_cached(&sql)?;
    for row in st.query_map(params_from_iter(&w.args), group_row)? {
        let row = row?;
        if let Some(&pos) = index.get(&(row.id.clone(), row.pid)) {
            let group = &mut out[pos];
            group.stored += row.stored;
            group.total += row.total;
            group.first_seq = match (group.first_seq, row.first_seq) {
                (Some(x), Some(y)) => Some(x.min(y)),
                (x, y) => x.or(y),
            };
        } else {
            index.insert((row.id.clone(), row.pid), out.len());
            out.push(row);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_codec_roundtrip_and_rejects_garbage() {
        let p = [
            ("a", Param::Int(-3)),
            ("pid", Param::Pid(0x1FFF)),
            ("long:nom", Param::Text("x:1:y é".into())),
            ("u", Param::UInt(u64::MAX)),
            ("vide", Param::Text(String::new())),
        ];
        let s = encode_params(p.iter().map(|(n, v)| (*n, v)));
        let back = decode_params(&s).unwrap();
        let want: Vec<_> = p
            .iter()
            .map(|(n, v)| ((*n).to_owned(), v.clone()))
            .collect();
        assert_eq!(back, want);
        assert_eq!(decode_params(""), Some(vec![]));
        for bad in [
            "x1:a1:b",
            "i1:a2:zz",
            "i9:a",
            "t1:a5:b",
            "u1:a1:-",
            "p1:a6:999999",
            "t",
        ] {
            assert_eq!(decode_params(bad), None, "{bad}");
        }
    }

    /// Cause mal formée en base (code inconnu, moitié de cause) : erreur de lecture.
    #[test]
    fn bad_cause_is_an_error() {
        let c = Connection::open_in_memory().unwrap();
        crate::schema::create(&c).unwrap();
        for (seq, ind, packet) in [
            (0, Some("2.3"), Some(1)),
            (1, Some("1.4"), None),
            (2, None, Some(1)),
            (3, Some("2.3b"), Some(9)),
            (4, Some("loss"), Some(5)),
            (5, Some("Loss"), Some(5)),
            (6, Some("loss"), None),
        ] {
            c.execute(
                "INSERT INTO messages(seq, run, id, severity, family, sub_family, params,
                 cause_ind, cause_packet) VALUES (?1, 0, 'x', 0, 4, '', '', ?2, ?3)",
                params![seq, ind, packet],
            )
            .unwrap();
        }
        let read = |seq: i64| {
            c.query_row(
                &format!("SELECT {MESSAGE_COLUMNS} FROM messages WHERE seq = ?1"),
                [seq],
                read_message,
            )
        };
        for seq in [0, 1, 2, 5, 6] {
            assert!(read(seq).is_err(), "{seq}");
        }
        assert_eq!(read(4).unwrap().cause, Some(Cause::loss(5)));
        let ok = read(3).unwrap();
        assert_eq!(
            (ok.family, ok.cause),
            (
                Family::Tr101290,
                Some(Cause::indicator(Indicator::PcrDiscontinuity, 9))
            )
        );
    }

    /// C26 : l'écrivain oublie en mémoire les clés (compteurs, sourdine) d'une analyse remplacée.
    #[test]
    fn forgets_keys_of_replaced_run() {
        let mut c = Connection::open_in_memory().unwrap();
        crate::schema::create(&c).unwrap();
        let mut w = ReportWriter::new(Some(1), None);
        let def = ma_core::MsgDef {
            id: "tr-x",
            params: &[],
        };
        let m = |pid| Message::new(&def, Severity::Error, Family::Tr101290, "1.4").pid(pid);
        let tx = c.transaction().unwrap();
        w.insert(&tx, 0, &[m(1)]).unwrap();
        w.insert(&tx, 1, &[m(1), m(2), m(2)]).unwrap();
        w.insert(&tx, 2, &[m(1)]).unwrap();
        assert_eq!((w.counts.len(), w.muting.len()), (4, 4));
        // Aucune analyse remplacée (0) : rien n'est oublié, l'indexation non plus.
        w.forget_run(0);
        assert_eq!((w.counts.len(), w.muting.len()), (4, 4));
        w.forget_run(1);
        assert_eq!((w.counts.len(), w.muting.len()), (2, 2));
        assert!(w.counts.keys().all(|k| k.0 != 1));
        assert!(w.muting.keys().all(|k| k.0 != 1));
        w.finish(&tx).unwrap();
        let rows: i64 = tx
            .query_row("SELECT count(*) FROM message_counts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 2);
    }

    #[test]
    fn codes_roundtrip() {
        for s in [Severity::Error, Severity::Warning, Severity::Info] {
            assert_eq!(severity_of(severity_code(s)), Some(s));
        }
        for f in [
            Family::File,
            Family::Transport,
            Family::Video,
            Family::Decode,
            Family::Tr101290,
            Family::Syntax,
        ] {
            assert_eq!(family_of(family_code(f)), Some(f));
        }
        assert_eq!((severity_of(9), family_of(9)), (None, None));
        assert_eq!((pid_key(None), pid_key(Some(7))), (-1, 7));
    }
}
