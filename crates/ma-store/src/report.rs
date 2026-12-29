//! Rapport en base (spec M2b §3.1, RPT.SCALE.01) : messages, mise en sourdine, groupes,
//! pagination par curseur, compteurs.
//!
//! - `messages` : un message enregistré par ligne, `seq` (rowid) croissant `0, 1, 2…` dans
//!   l'ordre d'arrivée à l'écrivain, **avec des trous** : les messages d'une analyse remplacée
//!   sont supprimés (`runs.rs`) ; `run` : analyse du message (0 : indexation) ; paramètres
//!   sérialisés dans `params` (texte) ; position TR 101 290 (`packet`, `program`, `arrival`) et
//!   cause (`cause_ind` : code de l'indicateur, `cause_packet`), toutes deux présentes ou absentes ;
//!   `arrival_source` : origine de l'heure d'arrivée dont dépend le contrôle (1 : estimée) ;
//!   `manifest_playlist`, `manifest_line` : position d'un message de manifeste, recopiée de ses
//!   paramètres `playlist` (texte) et `line` (entier) quand il a les deux, `NULL` sinon ;
//! - `message_counts` : compteurs par `(run, id, pid, severity, family, sub_family,
//!   manifest_playlist, manifest_line)` (en pratique une ligne par clé de sourdine, et par ligne
//!   de manifeste pour un message de manifeste), « aucun PID » valant `-1`, « aucune ligne »
//!   `('', -1)` : `stored` (enregistrés), `total`
//!   (toutes les occurrences), `first_seq` (`seq` du premier message **enregistré** de la ligne,
//!   `NULL` tant qu'aucun ne l'est : jamais celui d'un autre message), `first_occ` (rang de la
//!   première occurrence parmi toutes les occurrences, enregistrées ou non : ordre des groupes).
//!   Un groupe `(id, pid)` est la somme de ses lignes, toutes analyses confondues ; les compteurs
//!   et les groupes restent exacts sous un filtre de gravité, de famille, de sous-famille ou de
//!   ligne de manifeste (sourdine de la ligne comprise).
//!
//! Index de `messages` : `seq` (rowid), `(id, pid)`, `severity`, `pid`, `(run, seq)`,
//! `(decode_idx, pid)` partiel (messages d'une image), `(manifest_playlist, manifest_line)` partiel
//! (filtre par ligne de manifeste : une page ne lit que les entrées de l'index de cette ligne ;
//! ses compteurs et ses groupes, celles de `message_counts_manifest`). Un filtre de famille ou de sous-famille
//! **seul** n'a pas d'index : une page parcourt la table par `seq` jusqu'à trouver `limit`
//! messages, donc toute la table si la (sous-)famille est rare ou absente. Les familles sont 5 et
//! couvrent en pratique de grandes parts du rapport ; un index de sous-famille sera ajouté si
//! l'interface (M6) filtre souvent sur une sous-famille rare.
//!
//! Rang d'une ligne (`seq_at_row`, D9 de M5) : les `seq` n'étant pas denses (analyses remplacées),
//! `message_marks(run, k, seq)` garde le `seq` du message de rang `k × MARK_STEP` de chaque
//! analyse, écrit par l'écrivain dans la transaction du message. Sous un filtre qui ne porte que
//! sur les analyses (`MessageFilter::is_plain`), le rang se résout par ces marques (une analyse :
//! accès direct ; deux à quatre : dichotomie sur `seq`) sans `OFFSET` de plus de
//! `MARK_STEP − 1` lignes ; sous tout autre filtre, `OFFSET` sur l'ensemble filtré.
//!
//! Analyses retenues (`RunScope`) : par défaut l'indexation (0) et l'analyse courante de chaque
//! genre (la plus récente de `runs`). Le critère de `run` n'est ajouté que si une analyse plus
//! ancienne existe encore, pour garder les plans des rapports sans analyse remplacée.
//!
//! Sourdine (D3 de M2b, D2 de M3) : clé `(run, id, pid)`, « aucun PID » comptant comme une
//! valeur. Au-delà de `mute_after` messages enregistrés pour une clé, les suivants ne sont plus
//! enregistrés, seul `total` augmente. Un message MP4 d'une piste déclarée ([`Message::track`])
//! a la clé `(run, id, pid, piste)` ; ces messages ont en plus un plafond commun par
//! `(run, id)` de [`TRACK_MUTE_FACTOR`] × `mute_after` (des pistes en nombre ne contournent pas
//! la sourdine). Les compteurs sont tenus par l'écrivain (cartes en
//! mémoire, une entrée par clé) et écrits dans `message_counts` à chaque transaction ; les
//! entrées d'une analyse remplacée sont oubliées ([`ReportWriter::forget_run`]).
//!
//! Masque ([`Store::mask_messages`]) : une analyse par piste retire des messages d'indexation qu'elle
//! répète. Leurs lignes passent dans `masked_messages`, les compteurs et les marques suivent ; tout revient
//! quand l'analyse est remplacée.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use ma_core::{
    ArrivalSource, Cause, CauseKind, Episode, Family, Indicator, Message, MessageSink, Param,
    Severity,
};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params, params_from_iter};

use crate::curves::NewEpisode;
use crate::error::StoreError;
use crate::runs::RunId;
use crate::search;
use crate::store::{Store, StoredMessage, TextRenderer};
use crate::verdicts::{MeasuredRow, Unjudged, Verdict, VerdictBatch};

/// Messages par lot envoyé à l'écrivain par [`StoreSink`].
pub const MESSAGE_BATCH: usize = 1_024;

/// Écart, en messages enregistrés d'une analyse, entre deux marques de `message_marks`.
pub const MARK_STEP: u64 = 4_096;

/// Analyses au plus dont le rang d'une ligne se résout par les marques (une par genre, plus
/// l'indexation) ; au-delà, `OFFSET`.
const MAX_MARK_RUNS: usize = 4;

/// Sélection d'un PID dans un filtre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PidSel {
    Pid(u16),
    /// Messages sans PID.
    None,
}

/// Analyses retenues par un filtre.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum RunScope {
    /// Analyse 0 (indexation) et analyse courante de chaque genre.
    #[default]
    Current,
    All,
    Only(Vec<RunId>),
}

/// Ligne d'une playlist de manifeste : valeurs des paramètres `playlist` (`"master"`,
/// `"variant:<n>"`, `"rendition:<n>"`) et `line` (à partir de 1) des messages retenus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestSel {
    pub playlist: String,
    pub line: u32,
}

/// Filtre du rapport : chaque liste vide ne filtre pas ; les critères se combinent par ET, les
/// valeurs d'une même liste par OU. `text` : recherche plein texte (mots en préfixe, par ET).
/// `manifest` : messages de cette ligne de manifeste seulement ; compteurs et groupes restent lus
/// sur `message_counts`, dont la clé porte la ligne : `muted` compte les occurrences de la ligne
/// mises en sourdine.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MessageFilter {
    pub severities: Vec<Severity>,
    pub families: Vec<Family>,
    pub sub_families: Vec<String>,
    pub pids: Vec<PidSel>,
    pub ids: Vec<String>,
    pub text: Option<String>,
    pub manifest: Option<ManifestSel>,
    /// Défaut : `Current`.
    pub runs: RunScope,
}

impl MessageFilter {
    /// Aucun critère autre que `runs` : le rang se résout par les marques.
    #[must_use]
    pub fn is_plain(&self) -> bool {
        self.severities.is_empty()
            && self.families.is_empty()
            && self.sub_families.is_empty()
            && self.pids.is_empty()
            && self.ids.is_empty()
            && self.text.is_none()
            && self.manifest.is_none()
    }
}

/// Erreurs et avertissements enregistrés d'un nœud `(pid, program)` (`None` : sans PID ou sans
/// programme).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeCounts {
    pub pid: Option<u16>,
    pub program: Option<u16>,
    pub errors: u64,
    pub warnings: u64,
}

/// Erreurs et avertissements enregistrés d'une piste MP4 (`track_ID`, colonne `track`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackCounts {
    pub track: u32,
    pub errors: u64,
    pub warnings: u64,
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

/// Début d'une page lue avec ses compteurs ([`Store::page_with_counts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAt {
    /// Curseur sur `seq`.
    Cursor(PageFrom),
    /// Ligne de rang donné sous le filtre (0 = première).
    Row(u64),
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
    /// Verdicts du lot en cours.
    verdicts: VerdictBatch,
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
            verdicts: VerdictBatch::default(),
        }
    }

    fn send(&mut self) -> Result<(), StoreError> {
        if self.batch.is_empty() && self.verdicts.is_empty() {
            return Ok(());
        }
        let batch = std::mem::replace(&mut self.batch, Vec::with_capacity(MESSAGE_BATCH));
        let verdicts = std::mem::take(&mut self.verdicts);
        self.store.put_messages(self.run, batch, verdicts)
    }

    fn send_if_full(&mut self) {
        if self.batch.len().max(self.verdicts.longest()) >= MESSAGE_BATCH {
            // Erreur gardée par le magasin (écrivain arrêté, base supprimée).
            let _ = self.send();
        }
    }

    /// Message `m` et le verdict qui le cite.
    pub fn push_with(&mut self, m: Message, v: Verdict) {
        self.verdicts.verdicts.push((Some(self.batch.len()), v));
        self.batch.push(m);
        self.send_if_full();
    }

    /// Message `m` et l'épisode de la piste `track` qu'il annonce ; `seq` : rang de l'épisode.
    pub fn push_episode(&mut self, m: Message, track: u32, seq: u32, episode: Episode) {
        let new = NewEpisode {
            track,
            seq,
            episode,
        };
        self.verdicts.episodes.push((self.batch.len(), new));
        self.batch.push(m);
        self.send_if_full();
    }

    /// Verdict sans message : ajoute ses occurrences à celles de sa clé.
    pub fn verdict(&mut self, v: Verdict) {
        self.verdicts.verdicts.push((None, v));
        self.send_if_full();
    }

    /// La règle `rule` n'a pas pu être jugée dans la séquence `seq` de la piste `track`.
    pub fn unjudged(&mut self, track: u32, seq: u32, rule: &'static str, why: &'static str) {
        self.verdicts.unjudged.push(Unjudged {
            track,
            seq,
            rule,
            why,
        });
        self.send_if_full();
    }

    /// Valeurs mesurées dans la séquence `m.seq` de la piste `track`.
    pub fn measured(&mut self, track: u32, m: MeasuredRow) {
        self.verdicts.measured.push((track, m));
        self.send_if_full();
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
        self.verdicts = VerdictBatch::default();
    }
}

impl MessageSink for StoreSink {
    fn push(&mut self, m: Message) {
        self.batch.push(m);
        self.send_if_full();
    }
}

impl Drop for StoreSink {
    fn drop(&mut self) {
        let _ = self.send();
    }
}

pub(crate) fn severity_code(s: Severity) -> i64 {
    match s {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
    }
}

pub(crate) fn severity_of(code: i64) -> Option<Severity> {
    Some(match code {
        0 => Severity::Error,
        1 => Severity::Warning,
        2 => Severity::Info,
        _ => return None,
    })
}

fn arrival_source_code(a: ArrivalSource) -> i64 {
    match a {
        ArrivalSource::Estimated => 1,
    }
}

fn arrival_source_of(code: i64) -> Option<ArrivalSource> {
    match code {
        1 => Some(ArrivalSource::Estimated),
        _ => None,
    }
}

fn family_code(f: Family) -> i64 {
    match f {
        Family::File => 0,
        Family::Transport => 1,
        Family::Video => 2,
        Family::Decode => 3,
        Family::Tr101290 => 4,
        Family::Syntax => 5,
        Family::Hls => 6,
        Family::Mp4 => 7,
        Family::Dash => 8,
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
        6 => Family::Hls,
        7 => Family::Mp4,
        8 => Family::Dash,
        _ => return None,
    })
}

/// Valeur de `pid` dans `message_counts` : « aucun » vaut -1.
fn pid_key(pid: Option<u16>) -> i64 {
    pid.map_or(-1, i64::from)
}

/// Piste d'un message (F3 de M8b) : [`Message::track`], posée par le lecteur pour une piste
/// déclarée dans le `moov` seulement (jamais lue du paramètre `track`, qu'un fragment peut
/// forger) ; recopiée dans `messages.track`.
fn track_of(m: &Message) -> Option<u32> {
    m.track
}

/// Plafond commun des messages de piste d'un même `(run, id)` : ce facteur × `mute_after`.
pub(crate) const TRACK_MUTE_FACTOR: u64 = 16;

/// Valeur de `track` dans `message_counts` : « aucune » vaut -1.
fn track_key(track: Option<u32>) -> i64 {
    track.map_or(-1, i64::from)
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

/// Position de manifeste d'un message (paramètres `playlist`, texte, et `line`, entier de 1 à
/// `u32::MAX`) : valeurs de `manifest_playlist` et `manifest_line` ; `None` s'il manque l'un des
/// deux (même règle que la position `ReportRow::manifest` du moteur).
fn manifest_of(m: &Message) -> Option<(&str, u32)> {
    let mut playlist = None;
    let mut line = None;
    for (name, v) in &m.params {
        match (*name, v) {
            ("playlist", Param::Text(t)) => playlist = playlist.or(Some(t.as_str())),
            ("line", Param::UInt(n)) => line = line.or_else(|| u32::try_from(*n).ok()),
            ("line", Param::Int(n)) => line = line.or_else(|| u32::try_from(*n).ok()),
            _ => {}
        }
    }
    Some((playlist?, line?))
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
     decode_idx, params, run, packet, program, arrival, cause_ind, cause_packet, arrival_source, \
     track";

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
        arrival_source: r
            .get::<_, Option<i64>>(15)?
            .map(|c| arrival_source_of(c).ok_or_else(|| bad_column(15, "origine de l'arrivée")))
            .transpose()?,
        track: r.get(16)?,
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
        arrival_source: m.arrival_source,
        track: m.track,
    }
}

/// Ligne de `message_counts` : `(analyse, id, pid, programme, gravité, famille, sous-famille,
/// ligne de manifeste, piste)`.
type CountKey = (
    RunId,
    &'static str,
    Option<u16>,
    Option<u16>,
    Severity,
    Family,
    &'static str,
    Option<(Box<str>, u32)>,
    Option<u32>,
);
/// Clé de sourdine : `(analyse, id, pid, piste)` (la piste d'un message MP4 joue le rôle du
/// PID : les messages d'une piste ne mettent pas en sourdine ceux d'une autre).
type MuteKey = (RunId, &'static str, Option<u16>, Option<u32>);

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

/// Colonnes de `messages`, dans l'ordre du schéma ; `masked_messages` a les mêmes, puis `by_run`.
const ALL_COLUMNS: &str = "seq, run, id, severity, family, sub_family, offset, pid, decode_idx, params, \
     packet, program, arrival, cause_ind, cause_packet, arrival_source, manifest_playlist, \
     manifest_line, track";

/// Messages d'une clé retirés par une analyse.
struct Masked {
    key: CountKey,
    stored: u64,
    /// Occurrences en sourdine, qui n'ont pas de ligne.
    muted: u64,
}

/// Valeur du seuil partagé qui désigne l'absence de sourdine (`None`).
pub(crate) const NO_MUTE: u32 = u32::MAX;

/// Partie « rapport » de l'écrivain : sourdine, `seq`, compteurs, texte de la recherche.
pub(crate) struct ReportWriter {
    /// Seuil de sourdine partagé avec le `Store` (`u32::MAX` : aucune), lu à chaque message.
    mute_after: Arc<AtomicU32>,
    renderer: Option<Arc<dyn TextRenderer>>,
    next_seq: u64,
    /// Occurrences reçues (enregistrées ou non).
    occurrences: u64,
    /// Messages enregistrés par clé de sourdine `(run, id, pid, piste)`.
    muting: HashMap<MuteKey, u64>,
    /// Messages de piste enregistrés par `(run, id)` (plafond commun).
    muting_tracks: HashMap<(RunId, &'static str), u64>,
    /// Messages enregistrés par analyse (rang des marques).
    stored: HashMap<RunId, u64>,
    counts: HashMap<CountKey, KeyCount>,
    /// Messages retirés par chaque analyse courante.
    masked: HashMap<RunId, Masked>,
}

impl ReportWriter {
    pub(crate) fn new(mute_after: Arc<AtomicU32>, renderer: Option<Arc<dyn TextRenderer>>) -> Self {
        ReportWriter {
            mute_after,
            renderer,
            next_seq: 0,
            occurrences: 0,
            muting: HashMap::new(),
            muting_tracks: HashMap::new(),
            stored: HashMap::new(),
            counts: HashMap::new(),
            masked: HashMap::new(),
        }
    }

    /// Écrit les messages non mis en sourdine de l'analyse `run` ; rend le nombre de lignes
    /// écrites, et le `seq` de chaque message (`None` : en sourdine).
    pub(crate) fn insert(
        &mut self,
        tx: &Transaction<'_>,
        run: RunId,
        msgs: &[Message],
    ) -> rusqlite::Result<(u64, Vec<Option<u64>>)> {
        let mut seqs = Vec::with_capacity(msgs.len());
        let mut st = tx.prepare_cached(
            "INSERT INTO messages(seq, id, severity, family, sub_family, offset, pid, decode_idx,
             params, run, packet, program, arrival, cause_ind, cause_packet, arrival_source,
             manifest_playlist, manifest_line, track)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
             ?18, ?19)",
        )?;
        let mut mark =
            tx.prepare_cached("INSERT INTO message_marks(run, k, seq) VALUES (?1, ?2, ?3)")?;
        let mut written = 0;
        for m in msgs {
            let occ = self.occurrences;
            self.occurrences += 1;
            let manifest = manifest_of(m);
            let track = track_of(m);
            let k = self
                .counts
                .entry((
                    run,
                    m.id,
                    m.pid,
                    m.program,
                    m.severity,
                    m.family,
                    m.sub_family,
                    manifest.map(|(p, l)| (Box::from(p), l)),
                    track,
                ))
                .or_insert(KeyCount {
                    stored: 0,
                    total: 0,
                    first_seq: None,
                    first_occ: occ,
                    dirty: true,
                });
            k.total += 1;
            k.dirty = true;
            let kept = self.muting.entry((run, m.id, m.pid, track)).or_insert(0);
            let mute = self.mute_after.load(Ordering::Relaxed);
            if mute != NO_MUTE && *kept >= u64::from(mute) {
                seqs.push(None);
                continue;
            }
            if track.is_some() {
                let all = self.muting_tracks.entry((run, m.id)).or_insert(0);
                if mute != NO_MUTE && *all >= u64::from(mute).saturating_mul(TRACK_MUTE_FACTOR) {
                    seqs.push(None);
                    continue;
                }
                *all += 1;
            }
            *kept += 1;
            let seq = self.next_seq;
            self.next_seq += 1;
            seqs.push(Some(seq));
            k.stored += 1;
            k.first_seq.get_or_insert(seq);
            let rank = self.stored.entry(run).or_insert(0);
            if rank.is_multiple_of(MARK_STEP) {
                mark.execute(params![run, *rank / MARK_STEP, seq])?;
            }
            *rank += 1;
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
                m.arrival_source.map(arrival_source_code),
                manifest.map(|(p, _)| p),
                manifest.map(|(_, l)| l),
                track,
            ])?;
            if let Some(r) = &self.renderer {
                search::index(tx, seq, &r.render(&to_stored(seq, run, m)))?;
            }
            written += 1;
        }
        Ok((written, seqs))
    }

    /// Écrit les compteurs modifiés (avant la validation de la transaction).
    pub(crate) fn finish(&mut self, tx: &Transaction<'_>) -> rusqlite::Result<()> {
        let mut st = tx.prepare_cached(
            "INSERT OR REPLACE INTO message_counts(run, id, pid, program, severity, family,
             sub_family, manifest_playlist, manifest_line, track, stored, total, first_seq,
             first_occ)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        )?;
        let mut none = tx.prepare_cached(
            "DELETE FROM message_counts WHERE run = ?1 AND id = ?2 AND pid = ?3 AND program = ?4
             AND severity = ?5 AND family = ?6 AND sub_family = ?7 AND manifest_playlist = ?8
             AND manifest_line = ?9 AND track = ?10",
        )?;
        for ((run, id, pid, program, severity, family, sub_family, manifest, track), k) in
            &mut self.counts
        {
            if !k.dirty {
                continue;
            }
            if k.total == 0 {
                // Toutes ses occurrences sont masquées.
                none.execute(params![
                    run,
                    id,
                    pid_key(*pid),
                    pid_key(*program),
                    severity_code(*severity),
                    family_code(*family),
                    sub_family,
                    manifest.as_ref().map_or("", |(p, _)| &**p),
                    manifest.as_ref().map_or(-1, |(_, l)| i64::from(*l)),
                    track_key(*track),
                ])?;
                k.dirty = false;
                continue;
            }
            st.execute(params![
                run,
                id,
                pid_key(*pid),
                pid_key(*program),
                severity_code(*severity),
                family_code(*family),
                sub_family,
                manifest.as_ref().map_or("", |(p, _)| &**p),
                manifest.as_ref().map_or(-1, |(_, l)| i64::from(*l)),
                track_key(*track),
                k.stored,
                k.total,
                k.first_seq,
                k.first_occ,
            ])?;
            k.dirty = false;
        }
        Ok(())
    }

    /// Retire du rapport les messages d'indexation `id` du PID `pid` des images `ranges`, une occurrence
    /// par image, tant que l'analyse `run` est courante. Une seule fois par analyse.
    pub(crate) fn mask(
        &mut self,
        tx: &Transaction<'_>,
        run: RunId,
        id: &'static str,
        pid: u16,
        ranges: &[(u32, u32)],
    ) -> rusqlite::Result<()> {
        let of = |k: &CountKey| k.0 == 0 && k.1 == id && k.2 == Some(pid);
        let Some((key, k)) = self.counts.iter_mut().find(|c| of(c.0)) else {
            return Ok(());
        };
        if self.masked.contains_key(&run) {
            return Ok(());
        }
        let [copy, delete] = mask_sql();
        let (mut copy, mut delete) = (tx.prepare_cached(&copy)?, tx.prepare_cached(&delete)?);
        let (mut stored, mut pictures) = (0, 0_u64);
        for (first, last) in ranges {
            copy.execute(params![first, last, pid, id, run])?;
            stored += delete.execute(params![first, last, pid, id])? as u64;
            pictures += u64::from(last.abs_diff(*first)) + 1;
        }
        let stored = stored.min(k.stored);
        let muted = pictures
            .saturating_sub(stored)
            .min(k.total.saturating_sub(k.stored));
        k.stored -= stored;
        k.total -= stored + muted;
        let masked = Masked {
            key: key.clone(),
            stored,
            muted,
        };
        self.masked.insert(run, masked);
        self.recount(tx, run)
    }

    /// Rend les messages que `run` masquait.
    pub(crate) fn unmask(&mut self, tx: &Transaction<'_>, run: RunId) -> rusqlite::Result<()> {
        let Some(m) = self.masked.get(&run) else {
            return Ok(());
        };
        tx.prepare_cached(&format!(
            "INSERT INTO messages({ALL_COLUMNS}) SELECT {ALL_COLUMNS} FROM masked_messages
             WHERE by_run = ?1"
        ))?
        .execute([run])?;
        tx.prepare_cached("DELETE FROM masked_messages WHERE by_run = ?1")?
            .execute([run])?;
        if let Some(k) = self.counts.get_mut(&m.key) {
            k.stored += m.stored;
            k.total += m.stored + m.muted;
        }
        self.recount(tx, run)?;
        self.masked.remove(&run);
        Ok(())
    }

    /// Premier message de la clé que `run` masque, et marques de l'indexation, d'après `messages`.
    fn recount(&mut self, tx: &Transaction<'_>, run: RunId) -> rusqlite::Result<()> {
        let Some(m) = self.masked.get(&run) else {
            return Ok(());
        };
        if let Some(k) = self.counts.get_mut(&m.key) {
            k.first_seq = tx
                .prepare_cached(
                    "SELECT min(seq) FROM messages WHERE id = ?1 AND pid = ?2 AND run = 0",
                )?
                .query_row(params![m.key.1, m.key.2], |r| r.get(0))?;
            k.dirty = true;
        }
        if m.stored == 0 {
            return Ok(());
        }
        let left = tx
            .prepare_cached("SELECT count(*) FROM messages WHERE run = 0")?
            .query_row([], |r| r.get(0))?;
        self.stored.insert(0, left);
        tx.prepare_cached("DELETE FROM message_marks WHERE run = 0")?
            .execute([])?;
        tx.prepare_cached(
            "INSERT INTO message_marks(run, k, seq)
             SELECT 0, rank / ?1, seq FROM
                 (SELECT seq, row_number() OVER (ORDER BY seq) - 1 AS rank
                  FROM messages WHERE run = 0)
             WHERE rank % ?1 = 0",
        )?
        .execute([MARK_STEP])?;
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
        self.muting_tracks.retain(|k, _| k.0 != run);
        self.stored.remove(&run);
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
    ///
    /// `counts` : le filtre porte sur `message_counts`, où « aucun PID » vaut -1.
    fn new(
        c: &Connection,
        f: &MessageFilter,
        fts: Option<&str>,
        counts: bool,
    ) -> rusqlite::Result<Where> {
        let mut w = Where {
            clauses: Vec::new(),
            args: Vec::new(),
            fts: fts.is_some(),
        };
        // Sous une ligne de manifeste, les autres critères ne sont pas cherchés dans leur index
        // (`+colonne`) : la requête part toujours de l'index de la ligne (`messages_manifest`,
        // `message_counts_manifest`), qui ne retient que les messages de la ligne (l'index de gravité, choisi sinon pour un `GROUP BY severity`,
        // parcourrait toutes les erreurs du rapport).
        let col = |c: &'static str| -> String {
            if f.manifest.is_some() {
                format!("+{c}")
            } else {
                c.to_owned()
            }
        };
        w.any(
            &col("severity"),
            f.severities.iter().map(|&s| severity_code(s).into()),
        );
        w.any(
            &col("family"),
            f.families.iter().map(|&x| family_code(x).into()),
        );
        w.any(
            &col("sub_family"),
            f.sub_families.iter().map(|s| s.clone().into()),
        );
        w.pids(&col("pid"), &f.pids, counts);
        w.any(&col("id"), f.ids.iter().map(|s| s.clone().into()));
        if let Some(m) = &f.manifest {
            // Mêmes colonnes dans `messages` et `message_counts`.
            w.clauses
                .push("manifest_playlist = ? AND manifest_line = ?".to_owned());
            w.args.push(m.playlist.clone().into());
            w.args.push(i64::from(m.line).into());
        }
        if let Some(q) = fts {
            w.push("messages_fts MATCH ?", q.to_owned().into());
        }
        if let Some(runs) = scoped_runs(c, &f.runs)? {
            // Aucune des analyses demandées n'est en base : la liste vide ne retient rien.
            if runs.is_empty() {
                w.clauses.push("0".to_owned());
            }
            w.any(&col("run"), runs.iter().map(|&r| i64::from(r).into()));
        }
        Ok(w)
    }

    /// Critère de PID : « aucun PID » est `NULL` dans `messages`, -1 dans `message_counts`.
    fn pids(&mut self, col: &str, sel: &[PidSel], counts: bool) {
        let some = sel.iter().filter_map(|s| match s {
            PidSel::Pid(p) => Some(i64::from(*p)),
            PidSel::None => None,
        });
        let none = sel.contains(&PidSel::None);
        let before = self.args.len();
        self.args.extend(some.map(Value::from));
        if none && counts {
            self.args.push((-1).into());
        }
        let n = self.args.len() - before;
        let mut parts = Vec::new();
        if n > 0 {
            parts.push(format!("{col} IN ({})", vec!["?"; n].join(", ")));
        }
        if none && !counts {
            parts.push(format!("{col} IS NULL"));
        }
        match parts.len() {
            0 => {}
            1 => self.clauses.push(parts.remove(0)),
            _ => self.clauses.push(format!("({})", parts.join(" OR "))),
        }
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

/// Analyses de `scope` à retenir : `None` quand elles couvrent toutes celles qui existent (aucun
/// critère de `run` à ajouter : les plans de requête restent ceux d'un rapport sans analyses
/// remplacées).
fn scoped_runs(c: &Connection, scope: &RunScope) -> rusqlite::Result<Option<Vec<RunId>>> {
    let wanted: Vec<RunId> = match scope {
        RunScope::All => return Ok(None),
        RunScope::Only(v) => v.clone(),
        RunScope::Current => {
            let mut v = vec![0];
            let mut st = c.prepare_cached("SELECT max(run) FROM runs GROUP BY kind, track")?;
            for r in st.query_map([], |r| r.get::<_, RunId>(0))? {
                v.push(r?);
            }
            v
        }
    };
    let mut existing = vec![0];
    let mut st = c.prepare_cached("SELECT run FROM runs")?;
    for r in st.query_map([], |r| r.get::<_, RunId>(0))? {
        existing.push(r?);
    }
    let mut wanted = wanted;
    wanted.sort_unstable();
    wanted.dedup();
    if existing.iter().all(|r| wanted.contains(r)) {
        return Ok(None);
    }
    Ok(Some(wanted))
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
    let (sql, args, desc) = page_query(c, f, fts, from, limit)?;
    let mut v = query_messages(c, &sql, &args)?;
    if desc {
        v.reverse();
    }
    Ok(v)
}

/// Requête de [`messages`], ses arguments et son sens (`true` : par `seq` décroissant).
fn page_query(
    c: &Connection,
    f: &MessageFilter,
    fts: Option<&str>,
    from: PageFrom,
    limit: u32,
) -> rusqlite::Result<(String, Vec<Value>, bool)> {
    let mut w = Where::new(c, f, fts, false)?;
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
    Ok((sql, w.args, desc))
}

/// `seq` de la ligne `row` (0 = première) sous `f` ; `None` au-delà de la dernière. Sous un filtre
/// qui ne porte que sur les analyses : par les marques, sans `OFFSET` de plus de
/// `MARK_STEP − 1` lignes ; sinon par `OFFSET` (`seq` n'est pas dense, une analyse remplacée y
/// laisse des trous).
pub(crate) fn seq_at_row(
    c: &Connection,
    f: &MessageFilter,
    fts: Option<&str>,
    row: u64,
) -> rusqlite::Result<Option<u64>> {
    if f.is_plain() {
        let runs = marked_runs(c, &f.runs)?;
        if runs.len() <= MAX_MARK_RUNS {
            return seq_by_marks(c, &runs, row);
        }
    }
    let w = Where::new(c, f, fts, false)?;
    let sql = format!(
        "SELECT {key} FROM {} WHERE {} ORDER BY {key} LIMIT 1 OFFSET ?",
        w.from(),
        w.sql(),
        key = w.key()
    );
    let mut args = w.args;
    args.push(int(row));
    c.prepare_cached(&sql)?
        .query_row(params_from_iter(&args), |r| r.get(0))
        .optional()
}

/// Analyses de `scope` qui ont au moins un message (elles ont une marque `k = 0`).
fn marked_runs(c: &Connection, scope: &RunScope) -> rusqlite::Result<Vec<RunId>> {
    let scoped = scoped_runs(c, scope)?;
    let mut st = c.prepare_cached("SELECT run FROM message_marks WHERE k = 0 ORDER BY run")?;
    let mut out = Vec::new();
    for r in st.query_map([], |r| r.get::<_, RunId>(0))? {
        let r = r?;
        if scoped.as_ref().is_none_or(|v| v.contains(&r)) {
            out.push(r);
        }
    }
    Ok(out)
}

fn seq_by_marks(c: &Connection, runs: &[RunId], row: u64) -> rusqlite::Result<Option<u64>> {
    match runs {
        [] => Ok(None),
        &[run] => {
            let mark: Option<u64> = c
                .prepare_cached("SELECT seq FROM message_marks WHERE run = ?1 AND k = ?2")?
                .query_row(params![run, row / MARK_STEP], |r| r.get(0))
                .optional()?;
            let Some(mark) = mark else { return Ok(None) };
            c.prepare_cached(
                "SELECT seq FROM messages WHERE run = ?1 AND seq >= ?2 ORDER BY seq
                 LIMIT 1 OFFSET ?3",
            )?
            .query_row(params![run, mark, row % MARK_STEP], |r| r.get(0))
            .optional()
        }
        _ => {
            // Plus petit `seq` dont le rang (nombre de messages de `seq` inférieur ou égal) vaut
            // `row + 1` ; il est celui d'un message, le rang ne montant que sur eux.
            let mut hi = 0;
            for &run in runs {
                let m: Option<u64> = c
                    .prepare_cached("SELECT max(seq) FROM messages WHERE run = ?1")?
                    .query_row([run], |r| r.get(0))?;
                hi = hi.max(m.unwrap_or(0));
            }
            if rank(c, runs, hi)? <= row {
                return Ok(None);
            }
            let mut lo = 0;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if rank(c, runs, mid)? > row {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            Ok(Some(lo))
        }
    }
}

/// Plus grande marque de l'analyse `?1` qui ne dépasse pas le `seq` `?2`. Les `seq` d'une
/// analyse croissent avec `k` : la recherche descend l'index `(run, seq)` (`message_marks_seq`)
/// en un pas, au lieu de parcourir par `k` décroissant toutes les marques au-delà de `?2`.
const MARK_AT_OR_BEFORE: &str = "SELECT k, seq FROM message_marks WHERE run = ?1 AND seq <= ?2
     ORDER BY seq DESC LIMIT 1";

/// Messages de `runs` de `seq` inférieur ou égal à `s`, par la plus grande marque qui ne dépasse
/// pas `s`.
fn rank(c: &Connection, runs: &[RunId], s: u64) -> rusqlite::Result<u64> {
    let mut total = 0;
    for &run in runs {
        let mark: Option<(u64, u64)> = c
            .prepare_cached(MARK_AT_OR_BEFORE)?
            .query_row(params![run, s], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((k, seq)) = mark else { continue };
        let after: u64 = c
            .prepare_cached(
                "SELECT count(*) FROM messages WHERE run = ?1 AND seq > ?2 AND seq <= ?3",
            )?
            .query_row(params![run, seq, s], |r| r.get(0))?;
        total += k * MARK_STEP + after + 1;
    }
    Ok(total)
}

/// `limit` messages au plus à partir de la ligne `row` (0 = premier message du filtre).
pub(crate) fn messages_at(
    c: &Connection,
    f: &MessageFilter,
    fts: Option<&str>,
    row: u64,
    limit: u32,
) -> rusqlite::Result<Vec<StoredMessage>> {
    let Some(seq) = seq_at_row(c, f, fts, row)? else {
        return Ok(Vec::new());
    };
    let from = seq.checked_sub(1).map_or(PageFrom::Start, PageFrom::After);
    messages(c, f, fts, from, limit)
}

/// Messages d'une image ([`crate::Store::messages_in_frame`]) : ceux que la colonne « Image » du
/// rapport (`ma-engine`) place sur l'image `decode_idx` de la piste `pid`, par ces voies :
///
/// - rattachés à `decode_idx` sur le PID de la piste (`pid` ; `None` : ES brut, messages sans
///   PID) ;
/// - rattachés à `decode_idx` dans un programme de `programs` (son `program`, sinon son PID parmi
///   `program_pids`), sans être à une autre piste vidéo : famille TR 101 290, sans PID, ou PID
///   hors de `video_pids` (l'image d'un tel message est celle de la vidéo par défaut de son
///   programme) ;
/// - sans `decode_idx`, situés par leur position dans `span` (`[début, fin)`, fin `None` : sans
///   borne), dans un programme de `programs` (même règle), ou sur le PID de la piste, hors famille
///   TR 101 290, quel que soit son rang dans le programme.
///
/// `programs`, `placed` et `span` vides : la première voie seule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrameScope {
    pub decode_idx: u32,
    pub pid: Option<u16>,
    /// Programmes dont la piste est la vidéo par défaut.
    pub programs: Vec<u16>,
    /// PID rangés dans ces programmes (programme d'un message qui n'a pas de `program`).
    pub program_pids: Vec<u16>,
    /// PID des pistes vidéo du fichier.
    pub video_pids: Vec<u16>,
    /// Positions situées dans l'image.
    pub span: Option<(u64, Option<u64>)>,
    /// Programmes de la piste dont une autre vidéo est celle par défaut, et les PID rangés dans ces
    /// programmes : leurs messages qui ne sont à aucune autre vidéo sont situés par leur position dans
    /// `span`, le `decode_idx` de ceux d'un autre PID étant celui d'une image de l'autre vidéo.
    pub placed: Vec<u16>,
    pub placed_pids: Vec<u16>,
}

/// `n` marques de paramètre (`?, ?, …`).
fn marks(n: usize) -> String {
    vec!["?"; n].join(", ")
}

/// Requête des messages de l'image `scope` et ses arguments (tous liés : le texte de la requête
/// ne dépend que du nombre de programmes et de PID, et reste dans le cache des requêtes).
///
/// Dans un TS (`scope.pid` présent), un message TR 101 290 n'est jamais rattaché par la voie de
/// la piste : son image est celle de la vidéo par défaut de son programme (même règle que
/// `Locator::frame` du moteur), qu'il soit sur le PID de cette piste ou non.
pub(crate) fn frame_query(
    c: &Connection,
    f: &MessageFilter,
    fts: Option<&str>,
    scope: &FrameScope,
    limit: u32,
) -> rusqlite::Result<(String, Vec<Value>)> {
    let mut w = Where::new(c, f, fts, false)?;
    let idx = i64::from(scope.decode_idx);
    let tr = family_code(Family::Tr101290);
    let mut args: Vec<Value> = Vec::new();
    let own = if let Some(p) = scope.pid {
        args.extend([idx.into(), i64::from(p).into(), tr.into()]);
        "(decode_idx = ? AND messages.pid = ? AND messages.family <> ?)"
    } else {
        args.push(idx.into());
        "(decode_idx = ? AND messages.pid IS NULL)"
    };
    let mut ways = vec![own.to_owned()];
    let int = |&v: &u16| Value::from(i64::from(v));
    // Message d'un des programmes : le sien, sinon celui de son PID.
    let within = |programs: &[u16], pids: &[u16]| {
        let mut sql = format!("messages.program IN ({})", marks(programs.len()));
        if !pids.is_empty() {
            sql = format!(
                "({sql} OR (messages.program IS NULL AND messages.pid IN ({})))",
                marks(pids.len())
            );
        }
        let args: Vec<Value> = programs.iter().chain(pids).map(int).collect();
        (sql, args)
    };
    let span = scope.span.map(|(from, to)| {
        let mut args = vec![clamp_i64(from)];
        let to = to.map_or("", |t| {
            args.push(clamp_i64(t));
            " AND messages.offset < ?"
        });
        (format!("messages.offset >= ?{to}"), args)
    });
    let videos = marks(scope.video_pids.len());
    if !scope.programs.is_empty() {
        let (in_program, in_args) = within(&scope.programs, &scope.program_pids);
        args.extend([idx.into(), tr.into()]);
        args.extend(scope.video_pids.iter().map(int));
        args.extend(in_args.iter().cloned());
        ways.push(format!(
            "(decode_idx = ? AND (messages.family = ? OR messages.pid IS NULL \
             OR messages.pid NOT IN ({videos})) AND {in_program})"
        ));
        if let Some((within_span, span_args)) = &span {
            args.extend(span_args.iter().cloned());
            args.push(tr.into());
            args.extend(scope.video_pids.iter().map(int));
            args.extend(in_args);
            ways.push(format!(
                "(decode_idx IS NULL AND {within_span} AND (messages.family = ? \
                 OR messages.pid IS NULL OR messages.pid NOT IN ({videos})) AND {in_program})"
            ));
        }
    }
    if let (Some(p), Some((within_span, span_args))) = (scope.pid, &span) {
        args.extend(span_args.iter().cloned());
        args.extend([i64::from(p).into(), tr.into()]);
        // `+` : jamais par l'index des PID, qui lirait tous les messages de la piste.
        ways.push(format!(
            "(decode_idx IS NULL AND {within_span} AND +messages.pid = ? AND messages.family <> ?)"
        ));
    }
    if let (false, Some((within_span, span_args))) = (scope.placed.is_empty(), span) {
        let (in_program, in_args) = within(&scope.placed, &scope.placed_pids);
        args.extend(span_args);
        args.push(tr.into());
        args.extend(scope.video_pids.iter().map(int));
        args.extend(in_args);
        ways.push(format!(
            "({within_span} AND (messages.family = ? OR messages.pid IS NULL \
             OR messages.pid NOT IN ({videos})) AND {in_program})"
        ));
    }
    w.clauses.push(format!("({})", ways.join(" OR ")));
    w.args.extend(args);
    let key = w.key();
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM {} WHERE {} ORDER BY {key} LIMIT ?",
        w.from(),
        w.sql()
    );
    w.args.push(limit.into());
    Ok((sql, w.args))
}

/// Position en `i64` (colonne SQLite), saturée.
fn clamp_i64(v: u64) -> Value {
    Value::from(i64::try_from(v).unwrap_or(i64::MAX))
}

/// Messages de l'image `scope`, par `seq`.
pub(crate) fn messages_of_frame(
    c: &Connection,
    f: &MessageFilter,
    fts: Option<&str>,
    scope: &FrameScope,
    limit: u32,
) -> rusqlite::Result<Vec<StoredMessage>> {
    let (sql, args) = frame_query(c, f, fts, scope, limit)?;
    query_messages(c, &sql, &args)
}

/// Message de `seq` donné.
pub(crate) fn message(c: &Connection, seq: u64) -> rusqlite::Result<Option<StoredMessage>> {
    c.prepare_cached(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages WHERE seq = ?1"
    ))?
    .query_row([seq], read_message)
    .optional()
}

/// Erreurs et avertissements enregistrés sous `f`, par `(pid, program)`, depuis
/// `message_counts` ; la recherche plein texte et la ligne de manifeste de `f` ne sont pas prises
/// en compte.
pub(crate) fn counts_by_node(
    c: &Connection,
    f: &MessageFilter,
) -> rusqlite::Result<Vec<NodeCounts>> {
    let f = MessageFilter {
        manifest: None,
        ..f.clone()
    };
    let w = Where::new(c, &f, None, true)?;
    let sql = format!(
        "SELECT pid, program, severity, sum(stored) FROM message_counts
         WHERE {} AND severity IN ({}, {}) GROUP BY pid, program, severity",
        w.sql(),
        severity_code(Severity::Error),
        severity_code(Severity::Warning),
    );
    let mut nodes: BTreeMap<(i64, i64), (u64, u64)> = BTreeMap::new();
    let mut st = c.prepare_cached(&sql)?;
    let mut rows = st.query(params_from_iter(&w.args))?;
    while let Some(r) = rows.next()? {
        let n = nodes.entry((r.get(0)?, r.get(1)?)).or_default();
        let stored: u64 = r.get(3)?;
        match severity_of(r.get(2)?) {
            Some(Severity::Error) => n.0 += stored,
            Some(Severity::Warning) => n.1 += stored,
            _ => return Err(bad_column(2, "gravité")),
        }
    }
    let key = |v: i64| u16::try_from(v).ok();
    Ok(nodes
        .into_iter()
        .filter(|&(_, (e, w))| e + w > 0)
        .map(|((pid, program), (errors, warnings))| NodeCounts {
            pid: key(pid),
            program: key(program),
            errors,
            warnings,
        })
        .collect())
}

/// Erreurs et avertissements enregistrés sous `f`, par piste MP4 (colonne `track` de
/// `message_counts`, F3 de M8b), pistes à zéro omises, par `track` croissant ; la recherche
/// plein texte et la ligne de manifeste de `f` ne sont pas prises en compte.
pub(crate) fn counts_by_track(
    c: &Connection,
    f: &MessageFilter,
) -> rusqlite::Result<Vec<TrackCounts>> {
    let f = MessageFilter {
        manifest: None,
        ..f.clone()
    };
    let w = Where::new(c, &f, None, true)?;
    let sql = format!(
        "SELECT track, severity, sum(stored) FROM message_counts
         WHERE {} AND track >= 0 AND severity IN ({}, {}) GROUP BY track, severity",
        w.sql(),
        severity_code(Severity::Error),
        severity_code(Severity::Warning),
    );
    let mut tracks: BTreeMap<i64, (u64, u64)> = BTreeMap::new();
    let mut st = c.prepare_cached(&sql)?;
    let mut rows = st.query(params_from_iter(&w.args))?;
    while let Some(r) = rows.next()? {
        let n = tracks.entry(r.get(0)?).or_default();
        let stored: u64 = r.get(2)?;
        match severity_of(r.get(1)?) {
            Some(Severity::Error) => n.0 += stored,
            Some(Severity::Warning) => n.1 += stored,
            _ => return Err(bad_column(1, "gravité")),
        }
    }
    Ok(tracks
        .into_iter()
        .filter(|&(_, (e, w))| e + w > 0)
        .filter_map(|(track, (errors, warnings))| {
            Some(TrackCounts {
                track: u32::try_from(track).ok()?,
                errors,
                warnings,
            })
        })
        .collect())
}

/// Compteurs sous le filtre : depuis `message_counts` sans recherche, depuis `messages` avec.
pub(crate) fn counts(
    c: &Connection,
    f: &MessageFilter,
    fts: Option<&str>,
) -> rusqlite::Result<MessageCounts> {
    let (sql, args) = counts_query(c, f, fts)?;
    let mut out = MessageCounts::default();
    let mut st = c.prepare_cached(&sql)?;
    let mut rows = st.query(params_from_iter(&args))?;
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

/// Requête de [`counts`] et ses arguments.
fn counts_query(
    c: &Connection,
    f: &MessageFilter,
    fts: Option<&str>,
) -> rusqlite::Result<(String, Vec<Value>)> {
    // Avec la recherche, la requête porte sur `messages` (« aucun PID » y est `NULL`).
    let per_message = fts.is_some();
    let w = Where::new(c, f, fts, !per_message)?;
    let sql = if per_message {
        format!(
            "SELECT severity, count(*), 0 FROM {} WHERE {} GROUP BY severity",
            w.from(),
            w.sql()
        )
    } else {
        format!(
            "SELECT severity, sum(stored), sum(total - stored) FROM message_counts WHERE {}
             GROUP BY severity",
            w.sql()
        )
    };
    Ok((sql, w.args))
}

/// Erreurs et avertissements enregistrés des analyses courantes situés dans une zone du
/// fichier : messages sans image dont la position est dans `offsets`, et messages rattachés à
/// une image de `frames` (rang de décodage). Deux requêtes indexées (`messages_span`,
/// `messages_frame`).
pub(crate) fn span_counts(
    c: &Connection,
    offsets: &std::ops::Range<u64>,
    frames: Option<&std::ops::Range<u32>>,
) -> rusqlite::Result<(u64, u64)> {
    let runs = scoped_runs(c, &RunScope::Current)?;
    let run_clause = runs
        .as_ref()
        .map_or_else(String::new, |r| format!(" AND run IN ({})", marks(r.len())));
    let run_args = || {
        runs.iter()
            .flatten()
            .map(|&r| Value::from(i64::from(r)))
            .collect::<Vec<Value>>()
    };
    let mut queries: Vec<(String, Vec<Value>)> = vec![(
        format!(
            "SELECT severity, count(*) FROM messages WHERE decode_idx IS NULL AND offset >= ? \
             AND offset < ?{run_clause} GROUP BY severity"
        ),
        [clamp_i64(offsets.start), clamp_i64(offsets.end)]
            .into_iter()
            .chain(run_args())
            .collect(),
    )];
    if let Some(f) = frames.filter(|f| !f.is_empty()) {
        queries.push((
            format!(
                "SELECT severity, count(*) FROM messages WHERE decode_idx >= ? AND decode_idx < ?\
                 {run_clause} GROUP BY severity"
            ),
            [
                Value::from(i64::from(f.start)),
                Value::from(i64::from(f.end)),
            ]
            .into_iter()
            .chain(run_args())
            .collect(),
        ));
    }
    let (mut errors, mut warnings) = (0u64, 0u64);
    for (sql, args) in queries {
        let mut st = c.prepare_cached(&sql)?;
        let mut rows = st.query(params_from_iter(&args))?;
        while let Some(r) = rows.next()? {
            let n: u64 = r.get(1)?;
            match severity_of(r.get(0)?) {
                Some(Severity::Error) => errors += n,
                Some(Severity::Warning) => warnings += n,
                Some(Severity::Info) => {}
                None => return Err(bad_column(0, "gravité")),
            }
        }
    }
    Ok((errors, warnings))
}

/// Messages d'une famille enregistrés dans une plage de positions (arbre des boîtes d'un MP4,
/// LED d'une boîte et « Voir le message » ; UI.BOX.01) : la pire gravité et le plus petit `seq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeMark {
    pub severity: Severity,
    pub seq: u64,
}

/// Requête d'une plage de [`range_marks`] : famille en littéral (l'index partiel
/// `messages_mp4`, `WHERE family = 7`, ne sert qu'à une requête qui porte la même constante).
fn range_marks_sql(family: Family, runs: Option<usize>) -> String {
    let run_clause = runs.map_or_else(String::new, |n| format!(" AND run IN ({})", marks(n)));
    format!(
        "SELECT min(severity), min(seq) FROM messages WHERE family = {} AND offset >= ? \
         AND offset < ?{run_clause}",
        family_code(family)
    )
}

/// Repère ([`RangeMark`]) de chaque plage de `ranges` (dans l'ordre ; `None` : aucun message),
/// messages de la famille `family`, analyses courantes. Aucun plafond de positions : une
/// requête par plage, chacune bornée par l'index aux messages de sa plage.
pub(crate) fn range_marks(
    c: &Connection,
    ranges: &[std::ops::Range<u64>],
    family: Family,
) -> rusqlite::Result<Vec<Option<RangeMark>>> {
    let runs = scoped_runs(c, &RunScope::Current)?;
    let mut st = c.prepare_cached(&range_marks_sql(family, runs.as_ref().map(Vec::len)))?;
    let mut out = Vec::with_capacity(ranges.len());
    for r in ranges {
        let args: Vec<Value> = [clamp_i64(r.start), clamp_i64(r.end)]
            .into_iter()
            .chain(runs.iter().flatten().map(|&x| Value::from(i64::from(x))))
            .collect();
        let row = st.query_row(params_from_iter(&args), |row| {
            let severity: Option<i64> = row.get(0)?;
            let seq: Option<u64> = row.get(1)?;
            Ok(severity.zip(seq))
        })?;
        out.push(match row {
            Some((sev, seq)) => Some(RangeMark {
                severity: severity_of(sev).ok_or_else(|| bad_column(0, "gravité"))?,
                seq,
            }),
            None => None,
        });
    }
    Ok(out)
}

/// Positions distinctes des messages de la famille `family` dans `range`, croissantes, les
/// `limit` premières, analyses courantes (recherche « avec message » des boîtes d'un MP4) : la
/// requête parcourt l'index partiel par position, bornée par `limit`.
pub(crate) fn mark_offsets(
    c: &Connection,
    range: &std::ops::Range<u64>,
    family: Family,
    limit: u32,
) -> rusqlite::Result<Vec<u64>> {
    let runs = scoped_runs(c, &RunScope::Current)?;
    let run_clause = runs
        .as_ref()
        .map_or_else(String::new, |r| format!(" AND run IN ({})", marks(r.len())));
    let sql = format!(
        "SELECT DISTINCT offset FROM messages WHERE family = {} AND offset >= ? \
         AND offset < ?{run_clause} ORDER BY offset LIMIT ?",
        family_code(family)
    );
    let args: Vec<Value> = [clamp_i64(range.start), clamp_i64(range.end)]
        .into_iter()
        .chain(runs.iter().flatten().map(|&x| Value::from(i64::from(x))))
        .chain(std::iter::once(Value::from(i64::from(limit))))
        .collect();
    c.prepare_cached(&sql)?
        .query_map(params_from_iter(&args), |r| r.get::<_, u64>(0))?
        .collect()
}

/// Plan de la requête de [`range_marks`] (tests : l'index partiel sert).
/// Copie, puis suppression, des messages d'une suite d'images que masque une analyse.
fn mask_sql() -> [String; 2] {
    // Sans l'index nommé, SQLite relit tous les messages de la clé pour chaque suite.
    let rows = "FROM messages INDEXED BY messages_frame
         WHERE decode_idx BETWEEN ?1 AND ?2 AND pid = ?3 AND id = ?4 AND run = 0";
    [
        format!(
            "INSERT INTO masked_messages({ALL_COLUMNS}, by_run) SELECT {ALL_COLUMNS}, ?5 {rows}"
        ),
        format!("DELETE {rows}"),
    ]
}

#[cfg(test)]
pub(crate) fn range_marks_plan(c: &Connection, family: Family) -> rusqlite::Result<String> {
    let sql = format!("EXPLAIN QUERY PLAN {}", range_marks_sql(family, None));
    let mut st = c.prepare(&sql)?;
    let rows = st.query_map([0i64, 1i64], |r| r.get::<_, String>(3))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?.join("\n"))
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

/// Groupes `(id, pid)` sous le filtre, dans l'ordre de leur première occurrence, les `limit`
/// premiers (`None` : tous). Le plafond est appliqué par la requête : temps et mémoire bornés.
pub(crate) fn groups(
    conn: &Connection,
    filter: &MessageFilter,
    fts: Option<&str>,
    limit: Option<u32>,
) -> rusqlite::Result<Vec<MessageGroup>> {
    let (sql, args) = groups_query(conn, filter, fts, limit)?;
    conn.prepare_cached(&sql)?
        .query_map(params_from_iter(&args), group_row)?
        .collect()
}

/// Requête de [`groups`] et ses arguments.
fn groups_query(
    conn: &Connection,
    filter: &MessageFilter,
    fts: Option<&str>,
    limit: Option<u32>,
) -> rusqlite::Result<(String, Vec<Value>)> {
    let per_message = fts.is_some();
    let w = Where::new(conn, filter, fts, !per_message)?;
    let mut args = w.args.clone();
    args.push(Value::Integer(limit.map_or(-1, i64::from)));
    let sql = if per_message {
        // Gravité et famille : celles de la ligne du `min(seq)` (colonnes nues, règle SQLite).
        format!(
            "SELECT id, pid, severity, family, count(*), count(*), min(seq) FROM {} WHERE {}
             GROUP BY id, pid ORDER BY min(seq) LIMIT ?",
            w.from(),
            w.sql()
        )
    } else {
        // Lignes de compteurs (une par clé en pratique) réunies par clé : la ligne de première
        // occurrence d'une clé donne gravité et famille du groupe, les compteurs s'additionnent.
        format!(
            "SELECT id, pid, severity, family, stored, total, first_seq FROM (
                 SELECT id, pid, severity, family,
                        sum(stored) OVER k AS stored, sum(total) OVER k AS total,
                        min(first_seq) OVER k AS first_seq, min(first_occ) OVER k AS key_occ,
                        row_number() OVER (PARTITION BY id, pid ORDER BY first_occ, run) AS rn
                 FROM message_counts WHERE {}
                 WINDOW k AS (PARTITION BY id, pid))
             WHERE rn = 1 ORDER BY key_occ, id, pid LIMIT ?",
            w.sql()
        )
    };
    Ok((sql, args))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LED des boîtes : l'index partiel `messages_mp4` (`WHERE family = 7`) sert la requête par
    /// plage ; la constante du schéma est le code de la famille MP4.
    #[test]
    fn range_marks_use_the_mp4_index() {
        assert_eq!(family_code(Family::Mp4), 7);
        let c = Connection::open_in_memory().unwrap();
        crate::schema::create(&c).unwrap();
        let plan = range_marks_plan(&c, Family::Mp4).unwrap();
        assert!(plan.contains("messages_mp4"), "{plan}");
    }

    /// Masquage d'une suite d'images : ses seuls messages sont lus, jamais tous ceux de l'indexation.
    #[test]
    fn mask_reads_only_the_messages_of_the_pictures() {
        let c = Connection::open_in_memory().unwrap();
        crate::schema::create(&c).unwrap();
        for sql in mask_sql() {
            let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let zeros = vec![0i64; st.parameter_count()];
            let plan: Vec<String> = st
                .query_map(rusqlite::params_from_iter(zeros), |r| r.get(3))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            let plan = plan.join(" ; ");
            assert!(
                plan.contains("messages_frame (decode_idx>? AND decode_idx<?)"),
                "{plan}"
            );
        }
    }

    /// Recherche de marque du rang : un pas dans l'index `(run, seq)`, sans parcourir les marques
    /// au-delà de `seq` (coût en nombre de marques, report de la Tâche 2 de M5).
    #[test]
    fn mark_lookup_searches_the_seq_index() {
        let c = Connection::open_in_memory().unwrap();
        crate::schema::create(&c).unwrap();
        let plan: Vec<String> = c
            .prepare(&format!("EXPLAIN QUERY PLAN {MARK_AT_OR_BEFORE}"))
            .unwrap()
            .query_map(params![1, 1_000], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let plan = plan.join(" ; ");
        assert!(
            plan.contains("message_marks_seq (run=? AND seq<?)"),
            "{plan}"
        );
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
        // Résultat : la plus grande marque qui ne dépasse pas `seq`, par analyse.
        for (run, k, seq) in [(1, 0, 5), (1, 1, 900), (1, 2, 4_000), (2, 0, 950)] {
            c.execute(
                "INSERT INTO message_marks(run, k, seq) VALUES (?1, ?2, ?3)",
                params![run, k, seq],
            )
            .unwrap();
        }
        let at = |run: u32, s: u64| {
            c.query_row(MARK_AT_OR_BEFORE, params![run, s], |r| {
                Ok((r.get::<_, u64>(0)?, r.get::<_, u64>(1)?))
            })
            .optional()
            .unwrap()
        };
        assert_eq!(at(1, 4), None);
        assert_eq!(at(1, 5), Some((0, 5)));
        assert_eq!(at(1, 3_999), Some((1, 900)));
        assert_eq!(at(1, u64::MAX >> 1), Some((2, 4_000)));
        assert_eq!(at(2, 1_000), Some((0, 950)));
    }

    /// Plan d'une requête (colonne `detail` de `EXPLAIN QUERY PLAN`), étapes jointes par « ; ».
    fn plan_of(c: &Connection, sql: &str, args: &[Value]) -> String {
        c.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map(params_from_iter(args), |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
            .join(" ; ")
    }

    /// Base de 2 000 messages HLS, trois sur quatre sur une ligne de 1 à 50 de `variant:0`, et
    /// deux analyses remplacées encore en base (le critère de `run` s'ajoute aux requêtes).
    fn manifest_db() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        crate::schema::create(&c).unwrap();
        let def = ma_core::MsgDef {
            id: "hls-x",
            params: &[],
        };
        let mut w = ReportWriter::new(Arc::new(AtomicU32::new(NO_MUTE)), None);
        let tx = c.transaction().unwrap();
        let msgs: Vec<Message> = (0..2_000u32)
            .map(|i| {
                let m = Message::new(&def, Severity::Warning, Family::Hls, "Parsing");
                if i % 4 == 0 {
                    m
                } else {
                    m.at_manifest("variant:0", i % 50 + 1)
                }
            })
            .collect();
        w.insert(&tx, 0, &msgs).unwrap();
        w.finish(&tx).unwrap();
        tx.execute(
            "INSERT INTO runs(run, kind, config, status, bytes_done, bytes_total)
             VALUES (1, 4, '', 0, 0, 0), (2, 4, '', 0, 0, 0)",
            [],
        )
        .unwrap();
        tx.commit().unwrap();
        c
    }

    /// Ligne 7 de `variant:0`, avec les autres critères de `extra`.
    fn line_7(extra: MessageFilter) -> MessageFilter {
        MessageFilter {
            manifest: Some(ManifestSel {
                playlist: "variant:0".to_owned(),
                line: 7,
            }),
            ..extra
        }
    }

    /// Filtre par ligne de manifeste (Tâche 17c) : page, curseurs, rang, compteurs et groupes
    /// cherchent dans l'index `messages_manifest`, seul ou combiné à la gravité, à la famille, aux
    /// PID, aux identifiants ou aux analyses, sans parcourir la table ni trier (un rapport de
    /// centaines de milliers de messages ne lit que les entrées de la ligne).
    #[test]
    fn manifest_line_filter_searches_its_index() {
        let c = manifest_db();
        let line = line_7;
        let filters = [
            line(MessageFilter::default()),
            line(MessageFilter {
                severities: vec![Severity::Error, Severity::Warning],
                ..MessageFilter::default()
            }),
            line(MessageFilter {
                families: vec![Family::Hls],
                sub_families: vec!["Parsing".to_owned()],
                ..MessageFilter::default()
            }),
            line(MessageFilter {
                runs: RunScope::Only(vec![0, 2]),
                ..MessageFilter::default()
            }),
            line(MessageFilter {
                pids: vec![PidSel::None, PidSel::Pid(0x100)],
                ids: vec!["hls-x".to_owned()],
                ..MessageFilter::default()
            }),
        ];
        let uses_index = |what: &str, plan: &str| {
            assert!(
                plan.contains("_manifest (manifest_playlist=? AND manifest_line=?"),
                "{what} : {plan}"
            );
            // Aucun parcours de table (les sous-requêtes des groupes sont parcourues, elles ne
            // portent que les compteurs de la ligne).
            for table in ["SCAN messages", "SCAN message_counts"] {
                assert!(!plan.contains(table), "{what} : {plan}");
            }
        };
        // Sans statistiques (les bases de travail ne reçoivent jamais `ANALYZE`), puis avec.
        for analyzed in [false, true] {
            if analyzed {
                c.execute_batch("ANALYZE").unwrap();
            }
            for f in &filters {
                let what = |q: &str| format!("{q} {f:?} (ANALYZE : {analyzed})");
                for from in [
                    PageFrom::Start,
                    PageFrom::End,
                    PageFrom::After(10),
                    PageFrom::Before(1_000),
                ] {
                    let (sql, args, _) = page_query(&c, f, None, from, 100).unwrap();
                    let plan = plan_of(&c, &sql, &args);
                    uses_index(&what(&format!("page {from:?}")), &plan);
                    assert!(plan.contains("messages_manifest"), "{plan}");
                    assert!(!plan.contains("TEMP B-TREE"), "{plan}");
                }
                // Compteurs et groupes : `message_counts`, sourdine de la ligne comprise (le tri
                // du `GROUP BY` ne porte que sur les compteurs de la ligne).
                let (sql, args) = counts_query(&c, f, None).unwrap();
                let plan = plan_of(&c, &sql, &args);
                uses_index(&what("compteurs"), &plan);
                assert!(plan.contains("message_counts_manifest"), "{plan}");
                let (sql, args) = groups_query(&c, f, None, Some(10)).unwrap();
                let plan = plan_of(&c, &sql, &args);
                uses_index(&what("groupes"), &plan);
                assert!(plan.contains("message_counts_manifest"), "{plan}");
                // Rang d'une ligne (barre de défilement) : `OFFSET` dans l'index de la ligne.
                let w = Where::new(&c, f, None, false).unwrap();
                let sql = format!(
                    "SELECT seq FROM messages WHERE {} ORDER BY seq LIMIT 1 OFFSET ?",
                    w.sql()
                );
                let mut args = w.args;
                args.push(0.into());
                uses_index(&what("rang"), &plan_of(&c, &sql, &args));
            }
            // Avec une recherche : l'index plein texte mène (comme toute recherche), chaque
            // entrée jointe à son message par la clé ; jamais de parcours de `messages`.
            let f = &filters[0];
            for (sql, args) in [
                {
                    let (sql, args, _) =
                        page_query(&c, f, Some("autre*"), PageFrom::Start, 100).unwrap();
                    (sql, args)
                },
                counts_query(&c, f, Some("autre*")).unwrap(),
                groups_query(&c, f, Some("autre*"), Some(10)).unwrap(),
            ] {
                let plan = plan_of(&c, &sql, &args);
                assert!(plan.contains("messages_fts VIRTUAL TABLE"), "{plan}");
                assert!(!plan.contains("SCAN messages "), "{plan}");
                assert!(
                    plan.contains("SEARCH messages USING INTEGER PRIMARY KEY"),
                    "{plan}"
                );
            }
        }
    }

    /// Résultats du filtre par ligne sur la même base : 20 messages sur la ligne 7 (i ≡ 6
    /// mod 50, hors i ≡ 0 mod 4), tous en avertissement ; aucun sur une autre playlist.
    #[test]
    fn manifest_line_filter_reads_the_line_only() {
        let c = manifest_db();
        let f = &line_7(MessageFilter::default());
        let page = messages(&c, f, None, PageFrom::Start, 500).unwrap();
        assert_eq!(page.len(), 20);
        assert!(page.windows(2).all(|p| p[0].seq < p[1].seq));
        assert_eq!(
            counts(&c, f, None).unwrap(),
            MessageCounts {
                errors: 0,
                warnings: 20,
                infos: 0,
                muted: 0
            }
        );
        let g = groups(&c, f, None, None).unwrap();
        assert_eq!((g.len(), g[0].stored, g[0].total), (1, 20, 20));
        assert_eq!(g[0].first_seq, Some(page[0].seq));
        let other = MessageFilter {
            manifest: Some(ManifestSel {
                playlist: "variant:9".to_owned(),
                line: 7,
            }),
            ..MessageFilter::default()
        };
        assert_eq!(
            messages(&c, &other, None, PageFrom::Start, 10)
                .unwrap()
                .len(),
            0
        );
        assert_eq!(counts(&c, &other, None).unwrap(), MessageCounts::default());
        // Arbre de structure : la ligne n'y est pas prise en compte (une seule requête sur
        // `message_counts`).
        assert_eq!(
            counts_by_node(&c, f).unwrap(),
            counts_by_node(&c, &MessageFilter::default()).unwrap()
        );
    }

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
        let mut w = ReportWriter::new(Arc::new(AtomicU32::new(1)), None);
        let def = ma_core::MsgDef {
            id: "tr-x",
            params: &[],
        };
        let m = |pid| Message::new(&def, Severity::Error, Family::Tr101290, "p1").pid(pid);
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
            Family::Hls,
            Family::Mp4,
        ] {
            assert_eq!(family_of(family_code(f)), Some(f));
        }
        assert_eq!((severity_of(9), family_of(9)), (None, None));
        assert_eq!((pid_key(None), pid_key(Some(7))), (-1, 7));
    }
}
