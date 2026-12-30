//! Table de correspondance d'une copie locale (M8g, `COPY.TABLE.01`) : « correspondance.txt »
//! relie chaque nom local à son adresse demandée et finale, avec sa taille et son état.
//!
//! UTF-8, lignes terminées par LF, champs séparés par une tabulation (une URL sérialisée n'en
//! contient pas). Première ligne, puis `etat`, `format`, `adresse`, `copie`, `direct`, `choix`,
//! les lignes `manifeste`, « -- », et une ligne par ressource : `copie`, `absent`, `distant` ou,
//! dans une table `en-cours` seulement, `attendu` et `etranger` (nom déjà cité, dont le fichier n'est
//! pas de la copie). « = » : adresse finale égale à la demandée.
//!
//! **Lue, elle n'est pas sûre** : noms relus par [`LocalName::parse`], bornes d'en-tête, de corps,
//! de ligne et de nombre de lignes, aucune allocation d'après une valeur annoncée. [`write()`]
//! relit chaque ligne qu'il forme : il n'écrit jamais une table que [`read`] refuserait.

use std::collections::HashSet;
use std::fmt::{self, Write as _};
use std::hash::Hash;
use std::io::{self, BufRead, Read as _, Write};

use ma_core::mask_userinfo;
use ma_dash::RepRef;
use ma_io::NetErrorKind;
use sha2::{Digest, Sha256};
use url::Url;

use super::names::LocalName;
use super::{CopyChoice, DashCopyChoice, ManifestKind};
use crate::ott::MpdTime;

/// Nom du fichier de la table, à la racine de la copie.
pub const TABLE: &str = "correspondance.txt";
/// Dossier des manifestes reçus.
const ORIGINALS: &str = "origine/";
/// Cause d'une ligne `absent` sans nom ([`Entry::Uncopiable`]).
const UNCOPIABLE: &str = "non-copiable";
/// Début de la première ligne, suivi de la version.
const MAGIC: &str = "media-analyzer correspondance ";

/// Octets de l'en-tête (« -- » compris), et de sa ligne `choix`, qui cite chaque Representation.
const HEAD_MAX: usize = 1 << 20;
/// Octets du corps.
const BODY_MAX: usize = 256 << 20;
/// Octets d'une autre ligne, hors LF.
const LINE_MAX: usize = 9 << 10;
/// Lignes du corps.
const LINES_MAX: usize = 1_100_000;

/// En-tête d'une table.
#[derive(Clone, PartialEq, Eq)]
pub struct Head {
    /// Copie finie ; sinon les tailles ne font pas foi et des lignes peuvent être `attendu`.
    pub done: bool,
    pub format: ManifestKind,
    /// Adresse demandée.
    pub url: Url,
    /// Début de la copie, aussi l'heure des fenêtres d'un MPD dynamique.
    pub at: MpdTime,
    pub live: bool,
    pub choice: TableChoice,
    pub manifests: Vec<ManifestLine>,
}

/// Choix de l'utilisateur, selon le format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableChoice {
    Hls(CopyChoice),
    Dash(DashCopyChoice),
}

impl TableChoice {
    /// Tout ce que demande `o` est déjà demandé ici ; deux formats ne se couvrent pas.
    #[must_use]
    pub fn covers(&self, o: &TableChoice) -> bool {
        match (self, o) {
            (TableChoice::Hls(a), TableChoice::Hls(b)) => {
                list_covers(a.variants.as_deref(), b.variants.as_deref())
                    && (a.audio || !b.audio)
                    && (a.iframe || !b.iframe)
            }
            (TableChoice::Dash(a), TableChoice::Dash(b)) => {
                list_covers(a.reps.as_deref(), b.reps.as_deref())
                    && (a.audio || !b.audio)
                    && (a.text || !b.text)
                    && (a.images || !b.images)
            }
            _ => false,
        }
    }

    /// Rien n'est choisi : la fenêtre de choix s'ouvre et demande la liste.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        let none = |list: bool, others: &[bool]| list && !others.contains(&true);
        match self {
            TableChoice::Hls(c) => none(
                c.variants.as_ref().is_some_and(Vec::is_empty),
                &[c.audio, c.iframe],
            ),
            TableChoice::Dash(c) => none(
                c.reps.as_ref().is_some_and(Vec::is_empty),
                &[c.audio, c.text, c.images],
            ),
        }
    }

    /// Choix cumulé (G10) ; une liste `None` (« toutes ») l'emporte. Formats différents : `self`,
    /// l'appelant n'élargit qu'une copie de même format.
    #[must_use]
    pub fn union(&self, o: &TableChoice) -> TableChoice {
        match (self, o) {
            (TableChoice::Hls(a), TableChoice::Hls(b)) => TableChoice::Hls(CopyChoice {
                variants: list_union(a.variants.as_deref(), b.variants.as_deref()),
                audio: a.audio || b.audio,
                iframe: a.iframe || b.iframe,
            }),
            (TableChoice::Dash(a), TableChoice::Dash(b)) => TableChoice::Dash(DashCopyChoice {
                reps: list_union(a.reps.as_deref(), b.reps.as_deref()),
                audio: a.audio || b.audio,
                text: a.text || b.text,
                images: a.images || b.images,
            }),
            _ => self.clone(),
        }
    }
}

fn list_covers<T: Eq + Hash>(a: Option<&[T]>, b: Option<&[T]>) -> bool {
    match (a, b) {
        (None, _) => true,
        (Some(_), None) => false,
        // Par ensemble : une table hostile ne coûte pas le produit des deux listes.
        (Some(a), Some(b)) => {
            let a: HashSet<&T> = a.iter().collect();
            b.iter().all(|x| a.contains(x))
        }
    }
}

fn list_union<T: Ord + Copy>(a: Option<&[T]>, b: Option<&[T]>) -> Option<Vec<T>> {
    let mut all = [a?, b?].concat();
    all.sort_unstable();
    all.dedup();
    Some(all)
}

/// Manifeste de la copie : réécrit, reçu (sous `origine/`), et son empreinte.
#[derive(Clone, PartialEq, Eq)]
pub struct ManifestLine {
    pub local: LocalName,
    pub original: LocalName,
    /// [`fingerprint`] des octets reçus.
    pub sha256: [u8; 32],
    pub url: Url,
    /// Adresse finale, après redirection.
    pub last: Url,
}

/// Une ressource de la copie.
#[derive(Clone, PartialEq, Eq)]
pub enum Entry {
    /// Reçue ; dans une table `en-cours`, déjà là quand la copie a été reprise.
    Copied {
        local: LocalName,
        len: u64,
        url: Url,
        last: Url,
    },
    Absent {
        local: LocalName,
        why: Why,
        url: Url,
        last: Url,
    },
    /// Laissée en ligne (clé, pilotage, intercalaire).
    Remote { url: Url },
    /// Pas encore reçue quand la table a été écrite (table `en-cours` seulement).
    Expected { local: LocalName, url: Url },
    /// Demandée par une Representation que la copie ne peut pas désigner : sans fichier ni nom.
    Uncopiable { url: Url },
    /// Un fichier que la copie n'a pas écrit tient la place d'un de ses manifestes (table `en-cours`
    /// seulement) : une reprise ne le prend pas pour le sien.
    Foreign { local: LocalName },
}

/// Cause d'une absence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// Échec réseau ; jamais [`NetErrorKind::Cancelled`].
    Net(NetErrorKind),
    NotMedia,
    Unreadable,
    /// Écriture impossible, lien ou place occupée.
    Place,
    /// `EXT-X-GAP`.
    Gap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub head: Head,
    pub entries: Vec<Entry>,
}

/// Défaut d'une table ; `line` à partir de 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableFault {
    Version,
    TooLarge,
    Line {
        line: u32,
    },
    Name {
        line: u32,
    },
    Duplicate {
        line: u32,
    },
    /// Un original n'a plus son empreinte (jugé à l'ouverture).
    Fingerprint,
    /// La table est un lien (jugé à l'ouverture).
    Link,
    /// Le disque ne la rend pas : droits, panne (jugé à l'ouverture).
    Io(std::io::ErrorKind),
}

/// Issue d'une lecture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read<T> {
    /// Pas une table de l'application : le manifeste voisin est ordinaire.
    NotATable,
    Bad(TableFault),
    Good(T),
}

/// Empreinte d'un manifeste reçu (SHA-256).
#[must_use]
pub fn fingerprint(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Lit une table entière.
pub fn read(mut r: impl BufRead) -> Read<Table> {
    let mut parser = Parser::default();
    let head = match parser.head(&mut r) {
        Read::Good(head) => head,
        Read::Bad(fault) => return Read::Bad(fault),
        Read::NotATable => return Read::NotATable,
    };
    let mut entries = Vec::new();
    loop {
        let entry = match parser.next(&mut r, LINE_MAX) {
            Ok(Some(line)) => parser.entry(&line, head.done),
            Ok(None) => return Read::Good(Table { head, entries }),
            Err(fault) => Err(fault),
        };
        match entry {
            Ok(e) => entries.push(e),
            Err(fault) => return Read::Bad(fault),
        }
    }
}

/// Lit l'en-tête seul : rien n'est analysé après « -- ».
pub fn read_head(mut r: impl BufRead) -> Read<Head> {
    Parser::default().head(&mut r)
}

/// Écrit la table. Les lignes partent au fil de l'eau : après une erreur, ce qui est écrit est à
/// jeter.
///
/// # Errors
/// Écriture ; `InvalidInput` si [`read`] refuserait la table (nom en double, adresse, borne,
/// `attendu` dans une table finie) ou si une absence vient d'une annulation.
pub fn write(t: &Table, mut w: impl Write) -> io::Result<()> {
    let head = head_text(&t.head);
    let mut parser = Parser::default();
    if !matches!(parser.head(&mut head.as_bytes()), Read::Good(_)) {
        return Err(refused());
    }
    w.write_all(head.as_bytes())?;
    for e in &t.entries {
        let mut line = entry_line(e).ok_or_else(refused)?;
        parser.entry(&line, t.head.done).map_err(|_| refused())?;
        line.push('\n');
        w.write_all(line.as_bytes())?;
    }
    w.flush()
}

fn refused() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "table de correspondance irrecevable",
    )
}

/// En-tête, « -- » compris.
fn head_text(h: &Head) -> String {
    let format = match h.format {
        ManifestKind::Hls => "hls",
        ManifestKind::Dash => "dash",
    };
    let choice = match &h.choice {
        TableChoice::Hls(c) => format!(
            "variants={}\taudio={}\tiframe={}",
            list_text(c.variants.as_deref(), u32::to_string),
            u8::from(c.audio),
            u8::from(c.iframe),
        ),
        TableChoice::Dash(c) => format!(
            "reps={}\taudio={}\ttext={}\timages={}",
            list_text(c.reps.as_deref(), |r| format!(
                "{}.{}.{}",
                r.period, r.set, r.rep
            )),
            u8::from(c.audio),
            u8::from(c.text),
            u8::from(c.images),
        ),
    };
    let mut out = format!(
        "{MAGIC}1\netat\t{}\nformat\t{format}\nadresse\t{}\ncopie\t{}\ndirect\t{}\nchoix\t{choice}\n",
        if h.done { "finie" } else { "en-cours" },
        h.url,
        h.at.unix_ns,
        if h.live { "oui" } else { "non" },
    );
    for m in &h.manifests {
        // Écrire dans une `String` ne peut échouer.
        let _ = writeln!(
            out,
            "manifeste\t{}\t{}\t{}\t{}\t{}",
            m.local.as_str(),
            m.original.as_str(),
            hex(&m.sha256),
            m.url,
            last_text(&m.url, &m.last),
        );
    }
    out.push_str("--\n");
    out
}

/// Ligne d'une ressource, sans LF ; `None` : la cause n'est pas une absence.
fn entry_line(e: &Entry) -> Option<String> {
    Some(match e {
        Entry::Copied {
            local,
            len,
            url,
            last,
        } => format!(
            "copie\t{}\t{len}\t{url}\t{}",
            local.as_str(),
            last_text(url, last)
        ),
        Entry::Absent {
            local,
            why,
            url,
            last,
        } => format!(
            "absent\t{}\t{}\t{url}\t{}",
            local.as_str(),
            cause_text(why)?,
            last_text(url, last)
        ),
        Entry::Remote { url } => format!("distant\t-\t-\t{url}\t="),
        Entry::Expected { local, url } => format!("attendu\t{}\t-\t{url}\t=", local.as_str()),
        Entry::Uncopiable { url } => format!("absent\t-\t{UNCOPIABLE}\t{url}\t="),
        Entry::Foreign { local } => format!("etranger\t{}\t-\t-\t=", local.as_str()),
    })
}

fn last_text<'a>(url: &Url, last: &'a Url) -> &'a str {
    if url == last { "=" } else { last.as_str() }
}

fn list_text<T>(list: Option<&[T]>, item: impl Fn(&T) -> String) -> String {
    list.map_or_else(
        || "*".to_owned(),
        |l| l.iter().map(item).collect::<Vec<_>>().join(","),
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn cause_text(why: &Why) -> Option<String> {
    let word = match why {
        Why::Net(kind) => match kind {
            NetErrorKind::Status(code) => return Some(format!("http-{code}")),
            NetErrorKind::Unreachable => "injoignable",
            NetErrorKind::Timeout => "delai",
            NetErrorKind::Certificate => "certificat",
            NetErrorKind::Protocol => "protocole",
            NetErrorKind::TooLarge => "trop-grand",
            NetErrorKind::Refused => "refuse",
            // Une annulation, ou l'état d'une copie, n'est pas une cause venue du serveur.
            NetErrorKind::Cancelled | NetErrorKind::NotCopied(_) | NetErrorKind::CopyAltered => {
                return None;
            }
        },
        Why::NotMedia => "pas-un-media",
        Why::Unreadable => "illisible",
        Why::Place => "emplacement",
        Why::Gap => "lacune",
    };
    Some(word.to_owned())
}

fn cause(word: &str) -> Option<Why> {
    if let Some(code) = word.strip_prefix("http-") {
        return Some(Why::Net(NetErrorKind::Status(code.parse().ok()?)));
    }
    Some(match word {
        "injoignable" => Why::Net(NetErrorKind::Unreachable),
        "delai" => Why::Net(NetErrorKind::Timeout),
        "certificat" => Why::Net(NetErrorKind::Certificate),
        "protocole" => Why::Net(NetErrorKind::Protocol),
        "trop-grand" => Why::Net(NetErrorKind::TooLarge),
        "refuse" => Why::Net(NetErrorKind::Refused),
        "pas-un-media" => Why::NotMedia,
        "illisible" => Why::Unreadable,
        "emplacement" => Why::Place,
        "lacune" => Why::Gap,
        _ => return None,
    })
}

/// Adresse telle que l'application l'écrit (forme sérialisée exacte).
fn address(s: &str) -> Option<Url> {
    Url::parse(s).ok().filter(|u| u.as_str() == s)
}

fn web(s: &str) -> Option<Url> {
    address(s).filter(|u| matches!(u.scheme(), "http" | "https"))
}

fn last_of(s: &str, url: &Url, parse: fn(&str) -> Option<Url>) -> Option<Url> {
    if s == "=" {
        Some(url.clone())
    } else {
        parse(s)
    }
}

/// Liste « * », vide ou séparée par des virgules, de la clé `key`.
#[allow(clippy::option_option)] // mal formée, « toutes », ou la liste
fn list<T>(field: &str, key: &str, item: impl Fn(&str) -> Option<T>) -> Option<Option<Vec<T>>> {
    match field.strip_prefix(key)?.strip_prefix('=')? {
        "*" => Some(None),
        "" => Some(Some(Vec::new())),
        v => v.split(',').map(item).collect::<Option<_>>().map(Some),
    }
}

fn flag(field: &str, key: &str) -> Option<bool> {
    match field.strip_prefix(key)?.strip_prefix('=')? {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

fn rep(s: &str) -> Option<RepRef> {
    let mut ranks = s.split('.').map(|r| r.parse().ok());
    let rep = RepRef {
        period: ranks.next()??,
        set: ranks.next()??,
        rep: ranks.next()??,
    };
    ranks.next().is_none().then_some(rep)
}

fn choice(format: ManifestKind, fields: &[&str]) -> Option<TableChoice> {
    Some(match (format, fields) {
        (ManifestKind::Hls, [variants, audio, iframe]) => TableChoice::Hls(CopyChoice {
            variants: list(variants, "variants", |v| v.parse().ok())?,
            audio: flag(audio, "audio")?,
            iframe: flag(iframe, "iframe")?,
        }),
        (ManifestKind::Dash, [reps, audio, text, images]) => TableChoice::Dash(DashCopyChoice {
            reps: list(reps, "reps", rep)?,
            audio: flag(audio, "audio")?,
            text: flag(text, "text")?,
            images: flag(images, "images")?,
        }),
        _ => return None,
    })
}

fn sha(s: &str) -> Option<[u8; 32]> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let (pairs, rest) = s.as_bytes().as_chunks::<2>();
    let mut out = [0; 32];
    if pairs.len() != out.len() || !rest.is_empty() {
        return None;
    }
    for (o, &[high, low]) in out.iter_mut().zip(pairs) {
        *o = digit(high)? << 4 | digit(low)?;
    }
    Some(out)
}

/// Lecture ligne à ligne : la même pour [`read`] et pour le contrôle de [`write`].
#[derive(Default)]
struct Parser {
    /// Rang de la dernière ligne lue.
    line: u32,
    head_bytes: usize,
    body_bytes: usize,
    body_lines: usize,
    /// Noms locaux déjà cités : manifestes, originaux, ressources.
    names: HashSet<LocalName>,
}

impl Parser {
    fn bad(&self) -> TableFault {
        TableFault::Line { line: self.line }
    }

    /// Ligne suivante, sans son LF ; `None` : fin. Jamais plus de `max` octets gardés.
    fn next(&mut self, r: &mut impl BufRead, max: usize) -> Result<Option<String>, TableFault> {
        self.line = self.line.saturating_add(1);
        let mut bytes = Vec::new();
        r.take(max as u64 + 1)
            .read_until(b'\n', &mut bytes)
            .map_err(|_| self.bad())?;
        if bytes.is_empty() {
            return Ok(None);
        }
        if bytes.pop_if(|b| *b == b'\n').is_none() {
            // Trop longue, ou coupée : une ligne entière finit par LF.
            return Err(if bytes.len() > max {
                TableFault::TooLarge
            } else {
                self.bad()
            });
        }
        String::from_utf8(bytes).map(Some).map_err(|_| self.bad())
    }

    /// Ligne d'en-tête, comptée.
    fn head_line(&mut self, r: &mut impl BufRead, max: usize) -> Result<String, TableFault> {
        let line = self.next(r, max)?.ok_or_else(|| self.bad())?;
        self.head_bytes += line.len() + 1;
        if self.head_bytes > HEAD_MAX || line.len() > max {
            return Err(TableFault::TooLarge);
        }
        Ok(line)
    }

    /// Valeur de la ligne « `key` ⇥ valeur », lue par `parse`.
    fn value<T>(
        &mut self,
        r: &mut impl BufRead,
        key: &str,
        parse: impl FnOnce(&str) -> Option<T>,
    ) -> Result<T, TableFault> {
        let max = if key == "choix" { HEAD_MAX } else { LINE_MAX };
        let line = self.head_line(r, max)?;
        line.strip_prefix(key)
            .and_then(|v| v.strip_prefix('\t'))
            .and_then(parse)
            .ok_or_else(|| self.bad())
    }

    /// Nom local ([`LocalName::parse`] écarte déjà la table et le verrou), qui ne masque ni le
    /// dossier des originaux ni la table.
    fn local(&self, s: &str) -> Result<LocalName, TableFault> {
        LocalName::parse(s)
            .filter(|_| s != "origine" && s.split('/').next() != Some(TABLE))
            .ok_or(TableFault::Name { line: self.line })
    }

    fn keep(&mut self, name: &LocalName) -> Result<(), TableFault> {
        if self.names.insert(name.clone()) {
            Ok(())
        } else {
            Err(TableFault::Duplicate { line: self.line })
        }
    }

    /// En-tête entier, première ligne comprise.
    fn head(&mut self, r: &mut impl BufRead) -> Read<Head> {
        // Première ligne : elle seule dit que le fichier est à nous.
        let Ok(Some(first)) = self.next(r, LINE_MAX) else {
            return Read::NotATable;
        };
        let version = first
            .strip_prefix(MAGIC)
            .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()));
        match version {
            None => Read::NotATable,
            Some("1") => {
                self.head_bytes = first.len() + 1;
                self.fields(r).map_or_else(Read::Bad, Read::Good)
            }
            Some(_) => Read::Bad(TableFault::Version),
        }
    }

    fn fields(&mut self, r: &mut impl BufRead) -> Result<Head, TableFault> {
        let done = self.value(r, "etat", |v| match v {
            "finie" => Some(true),
            "en-cours" => Some(false),
            _ => None,
        })?;
        let format = self.value(r, "format", |v| match v {
            "hls" => Some(ManifestKind::Hls),
            "dash" => Some(ManifestKind::Dash),
            _ => None,
        })?;
        let url = self.value(r, "adresse", web)?;
        let at = self.value(r, "copie", |v| {
            v.parse().ok().map(|unix_ns| MpdTime { unix_ns })
        })?;
        let live = self.value(r, "direct", |v| match v {
            "oui" => Some(true),
            "non" => Some(false),
            _ => None,
        })?;
        let choice = self.value(r, "choix", |v| {
            choice(format, &v.split('\t').collect::<Vec<_>>())
        })?;
        let mut manifests = Vec::new();
        loop {
            let text = self.head_line(r, LINE_MAX)?;
            if text == "--" {
                break;
            }
            manifests.push(self.manifest(&text)?);
        }
        Ok(Head {
            done,
            format,
            url,
            at,
            live,
            choice,
            manifests,
        })
    }

    fn manifest(&mut self, line: &str) -> Result<ManifestLine, TableFault> {
        let fields: Vec<&str> = line.split('\t').collect();
        let ["manifeste", local, original, sha256, url, last] = fields[..] else {
            return Err(self.bad());
        };
        let name = TableFault::Name { line: self.line };
        let local = self.local(local)?;
        let manifest = [".m3u8", ".mpd"]
            .iter()
            .any(|ext| local.as_str().ends_with(ext));
        if !manifest || local.as_str().starts_with(ORIGINALS) {
            return Err(name);
        }
        let original = self.local(original)?;
        if !original.as_str().starts_with(ORIGINALS) {
            return Err(name);
        }
        self.keep(&local)?;
        self.keep(&original)?;
        let sha256 = sha(sha256).ok_or_else(|| self.bad())?;
        let url = web(url).ok_or_else(|| self.bad())?;
        let last = last_of(last, &url, web).ok_or_else(|| self.bad())?;
        Ok(ManifestLine {
            local,
            original,
            sha256,
            url,
            last,
        })
    }

    /// Nom d'une ressource : jamais sous `origine/`, jamais deux fois.
    fn resource(&mut self, s: &str) -> Result<LocalName, TableFault> {
        let local = self.local(s)?;
        if local.as_str().starts_with(ORIGINALS) {
            return Err(TableFault::Name { line: self.line });
        }
        self.keep(&local)?;
        Ok(local)
    }

    /// Ligne du corps, comptée.
    fn entry(&mut self, line: &str, done: bool) -> Result<Entry, TableFault> {
        self.body_lines += 1;
        self.body_bytes += line.len() + 1;
        if line.len() > LINE_MAX || self.body_bytes > BODY_MAX || self.body_lines > LINES_MAX {
            return Err(TableFault::TooLarge);
        }
        let bad = self.bad();
        let fields: Vec<&str> = line.split('\t').collect();
        let [state, local, info, url, last] = fields[..] else {
            return Err(bad);
        };
        Ok(match state {
            "copie" => {
                let local = self.resource(local)?;
                let len = info.parse().map_err(|_| bad)?;
                let url = web(url).ok_or(bad)?;
                let last = last_of(last, &url, web).ok_or(bad)?;
                Entry::Copied {
                    local,
                    len,
                    url,
                    last,
                }
            }
            "absent" if local == "-" && info == UNCOPIABLE && last == "=" => Entry::Uncopiable {
                url: address(url).ok_or(bad)?,
            },
            // Adresse refusée comprise : tout schéma est admis, rien n'en est demandé.
            "absent" => {
                let local = self.resource(local)?;
                let why = cause(info).ok_or(bad)?;
                let url = address(url).ok_or(bad)?;
                let last = last_of(last, &url, address).ok_or(bad)?;
                Entry::Absent {
                    local,
                    why,
                    url,
                    last,
                }
            }
            "distant" if local == "-" && info == "-" && last == "=" => Entry::Remote {
                url: address(url).ok_or(bad)?,
            },
            "attendu" if !done && info == "-" && last == "=" => Entry::Expected {
                local: self.resource(local)?,
                url: web(url).ok_or(bad)?,
            },
            "etranger" if !done && info == "-" && url == "-" && last == "=" => {
                let local = self.local(local)?;
                if !self.names.contains(&local) {
                    return Err(bad);
                }
                Entry::Foreign { local }
            }
            _ => return Err(bad),
        })
    }
}

/// Adresse pour un journal : identifiants masqués.
struct Masked<'a>(&'a Url);

impl fmt::Debug for Masked<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&mask_userinfo(self.0.as_str()), f)
    }
}

impl fmt::Debug for Head {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Head")
            .field("done", &self.done)
            .field("format", &self.format)
            .field("url", &Masked(&self.url))
            .field("at", &self.at)
            .field("live", &self.live)
            .field("choice", &self.choice)
            .field("manifests", &self.manifests)
            .finish()
    }
}

impl fmt::Debug for ManifestLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ManifestLine")
            .field("local", &self.local)
            .field("original", &self.original)
            .field("sha256", &hex(&self.sha256))
            .field("url", &Masked(&self.url))
            .field("last", &Masked(&self.last))
            .finish()
    }
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Entry::Copied {
                local,
                len,
                url,
                last,
            } => f
                .debug_struct("Copied")
                .field("local", local)
                .field("len", len)
                .field("url", &Masked(url))
                .field("last", &Masked(last))
                .finish(),
            Entry::Absent {
                local,
                why,
                url,
                last,
            } => f
                .debug_struct("Absent")
                .field("local", local)
                .field("why", why)
                .field("url", &Masked(url))
                .field("last", &Masked(last))
                .finish(),
            Entry::Remote { url } => f.debug_struct("Remote").field("url", &Masked(url)).finish(),
            Entry::Expected { local, url } => f
                .debug_struct("Expected")
                .field("local", local)
                .field("url", &Masked(url))
                .finish(),
            Entry::Uncopiable { url } => f
                .debug_struct("Uncopiable")
                .field("url", &Masked(url))
                .finish(),
            Entry::Foreign { local } => f.debug_struct("Foreign").field("local", local).finish(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::BufReader;

    use ma_trace::covers;

    use super::*;

    const SHA: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn good() -> String {
        format!(
            "media-analyzer correspondance 1\n\
             etat\tfinie\n\
             format\tdash\n\
             adresse\thttps://demo:motdepasse@exemple.invalid/live/a.mpd\n\
             copie\t1798502400000000000\n\
             direct\tnon\n\
             choix\treps=0.0.0,0.0.1\taudio=1\ttext=0\timages=0\n\
             manifeste\tmanifest.mpd\torigine/manifest.mpd\t{SHA}\thttps://exemple.invalid/a.mpd\thttps://exemple.invalid/final/a.mpd\n\
             --\n\
             copie\tv1/init.mp4\t812\thttps://demo:motdepasse@exemple.invalid/init-1.mp4\t=\n\
             absent\tv1/seg-00004.m4s\thttp-404\thttps://demo:motdepasse@exemple.invalid/4.m4s\t=\n\
             distant\t-\t-\tskd://demo:motdepasse@exemple.invalid/cle\t=\n"
        )
    }

    fn read_str(s: &str) -> Read<Table> {
        read(s.as_bytes())
    }

    fn good_table() -> Table {
        match read_str(&good()) {
            Read::Good(t) => t,
            other => panic!("{other:?}"),
        }
    }

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn name(s: &str) -> LocalName {
        LocalName::parse(s).unwrap()
    }

    fn written(t: &Table) -> Vec<u8> {
        let mut out = Vec::new();
        write(t, &mut out).unwrap();
        out
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn good_table_is_read_and_written_back_identically() {
        let t = good_table();
        assert!(t.head.done);
        assert_eq!(t.head.format, ManifestKind::Dash);
        assert_eq!(t.head.at.unix_ns, 1_798_502_400_000_000_000);
        assert_eq!(t.head.manifests[0].sha256[31], 31);
        assert_eq!(t.entries.len(), 3);
        assert_eq!(String::from_utf8(written(&t)).unwrap(), good());
        assert_eq!(read_head(good().as_bytes()), Read::Good(t.head));
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn round_trip() {
        let whys = [
            NetErrorKind::Unreachable,
            NetErrorKind::Timeout,
            NetErrorKind::Status(503),
            NetErrorKind::Certificate,
            NetErrorKind::Protocol,
            NetErrorKind::TooLarge,
            NetErrorKind::Refused,
        ]
        .map(Why::Net)
        .into_iter()
        .chain([Why::NotMedia, Why::Unreadable, Why::Place, Why::Gap]);
        let url = u("http://exemple.invalid/a b?x=1&y=$$#f");
        let last = u("https://[2001:db8::1]:8443/é/b");
        let mut entries: Vec<Entry> = whys
            .enumerate()
            .map(|(i, why)| Entry::Absent {
                local: name(&format!("v1/seg-{i:05}.ts")),
                why,
                url: url.clone(),
                last: last.clone(),
            })
            .collect();
        entries.extend([
            Entry::Copied {
                local: name("v1/init.mp4"),
                len: u64::MAX,
                url: url.clone(),
                last: url.clone(),
            },
            Entry::Remote {
                url: u("data:text/plain;base64,AAAA"),
            },
            Entry::Expected {
                local: name("a1/seg-00001.aac"),
                url: url.clone(),
            },
            Entry::Uncopiable { url: url.clone() },
            Entry::Foreign {
                local: name("v1/index.m3u8"),
            },
        ]);
        let manifest = |local: &str| ManifestLine {
            local: name(local),
            original: name(&format!("origine/{}", local.replace('/', "-"))),
            sha256: fingerprint(local.as_bytes()),
            url: url.clone(),
            last: url.clone(),
        };
        let choices = [
            TableChoice::Hls(CopyChoice::default()),
            TableChoice::Hls(CopyChoice {
                variants: Some(vec![0, 7]),
                audio: true,
                iframe: true,
            }),
            TableChoice::Hls(CopyChoice {
                variants: Some(vec![]),
                ..CopyChoice::default()
            }),
            TableChoice::Dash(DashCopyChoice::default()),
            TableChoice::Dash(DashCopyChoice {
                reps: Some(vec![RepRef {
                    period: 1,
                    set: 2,
                    rep: u32::MAX,
                }]),
                audio: true,
                text: true,
                images: true,
            }),
            TableChoice::Dash(DashCopyChoice {
                reps: Some(vec![]),
                ..DashCopyChoice::default()
            }),
        ];
        for choice in choices {
            let format = match choice {
                TableChoice::Hls(_) => ManifestKind::Hls,
                TableChoice::Dash(_) => ManifestKind::Dash,
            };
            let t = Table {
                head: Head {
                    done: false,
                    format,
                    url: url.clone(),
                    at: MpdTime { unix_ns: -1 },
                    live: true,
                    choice,
                    manifests: vec![manifest("master.m3u8"), manifest("v1/index.m3u8")],
                },
                entries: entries.clone(),
            };
            assert_eq!(read(written(&t).as_slice()), Read::Good(t));
        }
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn tampered_tables_are_refused() {
        use TableFault::*;
        let good = good();
        for (from, to, fault) in [
            ("v1/init.mp4", "../../etc/passwd", Name { line: 10 }),
            ("v1/init.mp4", "/etc/passwd", Name { line: 10 }),
            ("v1/init.mp4", "v1/Init.mp4", Name { line: 10 }),
            ("v1/init.mp4", "correspondance.txt", Name { line: 10 }),
            ("v1/init.mp4", ".verrou", Name { line: 10 }),
            ("v1/init.mp4", "origine", Name { line: 10 }),
            (
                "v1/init.mp4",
                "correspondance.txt/init.mp4",
                Name { line: 10 },
            ),
            (
                "\tmanifest.mpd",
                "\tcorrespondance.txt/a.mpd",
                Name { line: 8 },
            ),
            ("v1/init.mp4", "origine/init.mp4", Name { line: 10 }),
            ("v1/init.mp4", "v1/seg-00004.m4s", Duplicate { line: 11 }),
            ("v1/init.mp4", "manifest.mpd", Duplicate { line: 10 }),
            ("origine/manifest.mpd", "manifest.mpd", Name { line: 8 }),
            ("\tmanifest.mpd", "\tmanifest.txt", Name { line: 8 }),
            ("\tmanifest.mpd", "\torigine/x.mpd", Name { line: 8 }),
            ("correspondance 1", "correspondance 2", Version),
            ("\t812\t", "\t-1\t", Line { line: 10 }),
            ("finie", "presque", Line { line: 2 }),
            ("format\tdash", "format\thls", Line { line: 7 }),
            ("\nadresse\thttps:", "\nadresse\tfile:", Line { line: 4 }),
            ("direct\tnon", "direct\tpeut-etre", Line { line: 6 }),
            ("audio=1", "audio=2", Line { line: 7 }),
            (SHA, &SHA[2..], Line { line: 8 }),
            ("--\n", "", Line { line: 9 }),
            (
                "https://demo:motdepasse@exemple.invalid/init-1.mp4",
                "file:///etc/passwd",
                Line { line: 10 },
            ),
            (
                "https://demo:motdepasse@exemple.invalid/init-1.mp4",
                "seg.mp4",
                Line { line: 10 },
            ),
            // Forme que l'application n'écrit pas.
            (
                "https://demo:motdepasse@exemple.invalid/init-1.mp4",
                "HTTP://exemple.invalid",
                Line { line: 10 },
            ),
            (
                "\t=\nabsent",
                "\tftp://exemple.invalid/x\nabsent",
                Line { line: 10 },
            ),
            ("http-404", "annule", Line { line: 11 }),
            ("http-404", "http-70000", Line { line: 11 }),
            // « attendu » dans une table finie.
            (
                "absent\tv1/seg-00004.m4s\thttp-404",
                "attendu\tv1/seg-00004.m4s\t-",
                Line { line: 11 },
            ),
            ("distant\t-\t-", "distant\tx\t-", Line { line: 12 }),
            // « etranger » dans une table finie ; « non-copiable » avec un nom.
            (
                "absent\tv1/seg-00004.m4s\thttp-404\thttps://demo:motdepasse@exemple.invalid/4.m4s",
                "etranger\tmanifest.mpd\t-\t-",
                Line { line: 11 },
            ),
            ("http-404", "non-copiable", Line { line: 11 }),
            ("cle\t=\n", "cle\t=", Line { line: 12 }),
            ("cle\t=\n", "cle\t=\t=\n", Line { line: 12 }),
            ("cle\t=\n", "cle\t=\n\n", Line { line: 13 }),
        ] {
            assert!(good.contains(from), "{from}");
            assert_eq!(
                read_str(&good.replacen(from, to, 1)),
                Read::Bad(fault),
                "{to}"
            );
        }
        // Table en cours : seul un nom cité peut être étranger.
        let foreign = |n: &str| {
            let t = good.replace("finie", "en-cours") + &format!("etranger\t{n}\t-\t-\t=\n");
            read_str(&t)
        };
        assert!(matches!(foreign("manifest.mpd"), Read::Good(_)));
        assert_eq!(foreign("v1/x.ts"), Read::Bad(Line { line: 13 }));
        let mut bytes = good.into_bytes();
        let at = bytes.len() - 4;
        bytes[at] = 0xff;
        assert_eq!(read(bytes.as_slice()), Read::Bad(Line { line: 12 }));
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn unrelated_text_is_not_a_table() {
        let long = "x".repeat(20_000);
        for text in [
            "",
            "\n",
            "#EXTM3U\n",
            "media-analyzer correspondance\n",
            "media-analyzer correspondance x\n",
            "media-analyzer correspondance 1 bis\n",
            " media-analyzer correspondance 1\n",
            long.as_str(),
        ] {
            assert_eq!(read_str(text), Read::NotATable, "{text:.40}");
        }
        assert_eq!(read([0xff, 0xfe, 0].as_slice()), Read::NotATable);
    }

    /// Répète `line(i)` pour `i` de 0 à `n`, sans jamais tenir le tout.
    struct Lines<F> {
        line: F,
        next: usize,
        n: usize,
        buf: Vec<u8>,
        at: usize,
    }

    impl<F: Fn(usize) -> String> io::Read for Lines<F> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.at == self.buf.len() {
                if self.next == self.n {
                    return Ok(0);
                }
                self.buf = (self.line)(self.next).into_bytes();
                (self.next, self.at) = (self.next + 1, 0);
            }
            let len = out.len().min(self.buf.len() - self.at);
            out[..len].copy_from_slice(&self.buf[self.at..self.at + len]);
            self.at += len;
            Ok(len)
        }
    }

    fn stream<F: Fn(usize) -> String>(start: &str, n: usize, line: F) -> impl BufRead {
        let lines = Lines {
            line,
            next: 0,
            n,
            buf: Vec::new(),
            at: 0,
        };
        BufReader::new(io::Read::chain(io::Cursor::new(start.to_owned()), lines))
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn bounds_are_typed() {
        let good = good();
        let (head, _) = good.split_once("--\n").unwrap();
        let body = format!("{head}--\n");
        let too_large = Read::Bad(TableFault::TooLarge);
        let distant = |len: usize| {
            let url = format!("http://exemple.invalid/{}", "a".repeat(len));
            move |_| format!("distant\t-\t-\t{url}\t=\n")
        };
        // Ligne.
        assert_eq!(read(stream(&body, 1, distant(LINE_MAX))), too_large);
        assert_eq!(
            read(stream("media-analyzer correspondance 1\n", 1, |_| "x"
                .repeat(1 << 24))),
            too_large
        );
        // Nombre de lignes.
        assert_eq!(read(stream(&body, LINES_MAX + 1, distant(1))), too_large);
        // Corps.
        assert_eq!(
            read(stream(&body, BODY_MAX / 8192 + 1, distant(8192))),
            too_large
        );
        // En-tête.
        let start = head.rsplit_once("manifeste").unwrap().0;
        let long = "a".repeat(8000);
        let manifest = move |i| {
            format!(
                "manifeste\tm{i}.mpd\torigine/m{i}.mpd\t{SHA}\thttp://exemple.invalid/{long}\t=\n"
            )
        };
        assert_eq!(
            read_head(stream(start, HEAD_MAX / 8000 + 1, manifest)),
            Read::Bad(TableFault::TooLarge)
        );
        // Une taille annoncée n'est qu'un nombre.
        let huge = good.replace("\t812\t", &format!("\t{}\t", u64::MAX));
        assert!(matches!(read_str(&huge), Read::Good(_)));
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn long_choice_line_is_read_back() {
        // 300 Periods de 6 qualités : bien au-delà de la borne d'une ligne ordinaire.
        let reps = (0..300)
            .flat_map(|period| {
                (0..6).map(move |rep| RepRef {
                    period,
                    set: 0,
                    rep,
                })
            })
            .collect();
        let mut t = good_table();
        t.head.choice = TableChoice::Dash(DashCopyChoice {
            reps: Some(reps),
            audio: true,
            ..DashCopyChoice::default()
        });
        let file = written(&t);
        assert!(file.split(|&b| b == b'\n').any(|l| l.len() > LINE_MAX));
        assert_eq!(read(file.as_slice()), Read::Good(t.clone()));
        assert_eq!(read_head(file.as_slice()), Read::Good(t.head));
        // Sa borne est celle de l'en-tête.
        let endless = good().replace("reps=0.0.0,", &format!("reps={}", "0.0.0,".repeat(1 << 18)));
        assert_eq!(read_str(&endless), Read::Bad(TableFault::TooLarge));
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn line_of_exactly_the_bound_is_accepted() {
        for (len, fits) in [(LINE_MAX, true), (LINE_MAX + 1, false)] {
            let start = "distant\t-\t-\thttp://exemple.invalid/";
            let line = format!("{start}{}\t=", "a".repeat(len - start.len() - 2));
            assert_eq!(line.len(), len);
            let read = read_str(&format!("{}{line}\n", good()));
            if fits {
                let Read::Good(t) = read else {
                    panic!("{read:?}");
                };
                assert_eq!(
                    String::from_utf8(written(&t)).unwrap().lines().last(),
                    Some(line.as_str())
                );
            } else {
                assert_eq!(read, Read::Bad(TableFault::TooLarge));
            }
        }
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn read_head_stops_at_the_separator() {
        let good = good();
        let (head, _) = good.split_once("--\n").unwrap();
        let cut = format!("{head}--\nn'importe quoi");
        assert_eq!(read_head(cut.as_bytes()), Read::Good(good_table().head));
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn write_refuses_what_read_would_refuse() {
        let refused = |t: &Table| {
            let e = write(t, Vec::new()).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        };
        let absent = |why| Entry::Absent {
            local: name("v1/seg-00009.ts"),
            why,
            url: u("http://exemple.invalid/x"),
            last: u("http://exemple.invalid/x"),
        };
        let expected = Entry::Expected {
            local: name("v1/seg-00009.ts"),
            url: u("http://exemple.invalid/x"),
        };
        let long = u(&format!("http://exemple.invalid/{}", "a".repeat(LINE_MAX)));
        for entry in [
            absent(Why::Net(NetErrorKind::Cancelled)),
            expected,
            good_table().entries[0].clone(),
            Entry::Remote { url: long },
        ] {
            let mut t = good_table();
            t.entries.push(entry);
            refused(&t);
        }
        let mut t = good_table();
        t.head.format = ManifestKind::Hls;
        refused(&t);
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn credentials_kept_in_file_masked_in_debug() {
        let t = good_table();
        let file = String::from_utf8(written(&t)).unwrap();
        assert!(file.contains("motdepasse"));
        let mut line = t.head.manifests[0].clone();
        line.url = t.head.url.clone();
        line.last = t.head.url.clone();
        let mut entries = t.entries.clone();
        entries.push(Entry::Expected {
            local: name("v1/x.ts"),
            url: t.head.url.clone(),
        });
        let shown = format!("{t:?} {line:?} {entries:?} {:?}", read_str(&file));
        assert!(!shown.contains("motdepasse"), "{shown}");
        assert!(shown.contains("exemple.invalid"));
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn union_and_covers() {
        let hls = |variants: Option<&[u32]>, audio, iframe| {
            TableChoice::Hls(CopyChoice {
                variants: variants.map(<[u32]>::to_vec),
                audio,
                iframe,
            })
        };
        let a = hls(Some(&[2, 0]), true, false);
        let b = hls(Some(&[1, 2]), false, true);
        let all = hls(None, false, false);
        assert!(!a.covers(&b) && !b.covers(&a));
        assert_eq!(a.union(&b), hls(Some(&[0, 1, 2]), true, true));
        assert!(a.union(&b).covers(&a) && a.union(&b).covers(&b));
        assert!(a.covers(&hls(Some(&[0]), false, false)));
        // `None` : toutes.
        assert!(all.covers(&hls(Some(&[9]), false, false)));
        assert!(!a.covers(&all));
        assert_eq!(a.union(&all), hls(None, true, false));

        let rep = |rep| RepRef {
            period: 0,
            set: 0,
            rep,
        };
        let dash = |reps: Option<&[u32]>, audio, text, images| {
            TableChoice::Dash(DashCopyChoice {
                reps: reps.map(|r| r.iter().map(|&r| rep(r)).collect()),
                audio,
                text,
                images,
            })
        };
        let c = dash(Some(&[1]), true, false, false);
        let d = dash(Some(&[0]), false, true, true);
        assert_eq!(c.union(&d), dash(Some(&[0, 1]), true, true, true));
        assert!(!c.covers(&d) && c.union(&d).covers(&d));
        assert_eq!(
            c.union(&dash(None, false, false, false)),
            dash(None, true, false, false)
        );
        for (less, more) in [
            (
                dash(None, false, true, true),
                dash(None, true, false, false),
            ),
            (
                dash(None, true, false, true),
                dash(None, false, true, false),
            ),
            (
                dash(None, true, true, false),
                dash(None, false, false, true),
            ),
        ] {
            assert!(!less.covers(&more));
        }
        // Deux formats : rien n'est couvert, rien n'est mêlé.
        assert!(!all.covers(&c));
        assert_eq!(a.union(&c), a);
    }

    #[test]
    #[covers("COPY.TABLE.01")]
    fn fingerprint_is_sha256() {
        assert_eq!(hex(&fingerprint(b"abc"))[..16], *"ba7816bf8f01cfea");
    }
}
