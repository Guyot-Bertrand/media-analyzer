//! Noms fabriqués et valeurs permises de l'export de diagnostic (DIAG.PRIV.01).
//!
//! Le fichier est fait pour être envoyé à quelqu'un d'autre : aucun nom réel n'y entre. Rien n'est
//! cherché ni remplacé dans un texte déjà écrit : l'écrivain ([`super::diagnostic`]) n'accepte que des
//! [`Safe`], et une `String` quelconque n'en fait pas un. Un `Safe` vient :
//! - d'un nombre, ou d'une constante du programme (`&'static str`) ;
//! - d'une énumération sans texte du contrat ([`Code`], liste fermée) ;
//! - d'un nom fabriqué par [`Names`] (`fichier-1`, `hote-2`…) ;
//! - d'une valeur retrouvée dans une liste fermée, dont c'est alors l'entrée qui est écrite.
//!
//! La même valeur donne toujours le même nom fabriqué dans un fichier : on voit que deux messages parlent
//! de la même URL sans savoir laquelle.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use crate::api::{
    AudioCodecName, BmffKindName, CodecName, DecodeModeName, HwDecode, IoKind, NetErrorName,
    NotDecodableReason, NotReadyReason, ParamValue, RequestField, SessionState, UnsupportedReason,
};
use crate::fluent;

/// Texte qui ne porte aucun nom réel (voir le module).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Safe(Cow<'static, str>);

impl Safe {
    #[cfg(test)]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `0x` et au moins `digits` chiffres.
    pub fn hex(v: u32, digits: usize) -> Safe {
        Safe(Cow::Owned(format!("0x{v:0digits$X}")))
    }

    /// Nom de la variante d'une énumération du contrat, en minuscules (`clock_break`).
    pub fn of<T: Code>(v: T) -> Safe {
        Safe(Cow::Owned(super::timing::code(&v)))
    }

    /// Titre ou phrase du catalogue, sans paramètre.
    pub fn rendered(r: &fluent::Renderer, def: ma_core::MsgDef) -> Safe {
        Safe(Cow::Owned(
            r.render(&crate::api::MsgRef::with(def, Vec::new())),
        ))
    }

    /// `a` puis `sep` puis `b`.
    pub fn join(a: &Safe, sep: &'static str, b: &Safe) -> Safe {
        Safe(Cow::Owned(format!("{}{sep}{}", a.0, b.0)))
    }
}

impl From<&'static str> for Safe {
    fn from(s: &'static str) -> Safe {
        Safe(Cow::Borrowed(s))
    }
}

impl From<bool> for Safe {
    fn from(b: bool) -> Safe {
        Safe::from(if b { "yes" } else { "no" })
    }
}

macro_rules! numbers {
    ($($t:ty)*) => {$(
        impl From<$t> for Safe {
            fn from(v: $t) -> Safe {
                Safe(Cow::Owned(v.to_string()))
            }
        }
    )*};
}
numbers!(u8 u16 u32 u64 usize i64);

/// Ligne du fichier : des `clé=valeur` séparées par une espace, clés et valeurs sans nom réel. Seule façon
/// d'écrire dans l'export ; en faire une d'une `String` ne compile pas.
#[derive(Debug, Default)]
pub(crate) struct Line(String);

impl Line {
    /// Ligne d'un seul texte : titre, phrase de l'en-tête.
    pub fn text(s: &Safe) -> Line {
        Line(s.0.replace(['\n', '\r'], " "))
    }

    /// Titre de section.
    pub fn title(s: &Safe) -> Line {
        Line(format!("== {} ==", s.0))
    }

    pub fn kv(self, key: &'static str, v: impl Into<Safe>) -> Line {
        self.pair(&Safe::from(key), &v.into())
    }

    pub fn opt(self, key: &'static str, v: Option<impl Into<Safe>>) -> Line {
        match v {
            Some(v) => self.kv(key, v),
            None => self,
        }
    }

    pub fn pair(mut self, key: &Safe, v: &Safe) -> Line {
        self.space();
        self.0.push_str(&key.0);
        self.0.push('=');
        self.0.push_str(&v.0);
        self
    }

    /// Mot seul, écrit si `on`.
    pub fn flag(mut self, word: &'static str, on: bool) -> Line {
        if on {
            self.space();
            self.0.push_str(word);
        }
        self
    }

    fn space(&mut self) {
        if !self.0.is_empty() {
            self.0.push(' ');
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Énumération (contrat ou index) faite de variantes sans donnée, à la forme `Debug` dérivée : une constante
/// du programme. N'ajouter ici que de telles énumérations.
pub(crate) trait Code: Copy + std::fmt::Debug {}

macro_rules! codes {
    ($($t:ty)*) => {$(impl Code for $t {})*};
}
codes!(AudioCodecName BmffKindName CodecName DecodeModeName HwDecode IoKind NetErrorName
    NotDecodableReason NotReadyReason RequestField SessionState UnsupportedReason
    crate::api::Severity ma_core::CountDoubt ma_core::Family ma_core::Leading ma_core::LostWhy
    ma_core::PictureType ma_core::Severity ma_core::StampSource
    ma_open::ott::OttFormat ma_open::ott::RenditionKind);

/// Ce que le catalogue des messages dit être du programme : identifiants, noms de paramètres, et valeurs
/// de paramètre qu'une phrase distingue (`{ $why -> [clock_break] … }`).
struct Catalog {
    ids: HashSet<&'static str>,
    params: HashSet<&'static str>,
    values: HashMap<(&'static str, &'static str), Vec<&'static str>>,
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// Mot au début de `s`.
fn word(s: &str) -> &str {
    s.split(|c| !is_word(c)).next().unwrap_or_default()
}

impl Catalog {
    fn read(source: &'static str) -> Catalog {
        let mut c = Catalog {
            ids: HashSet::new(),
            params: fluent_context().collect(),
            values: HashMap::new(),
        };
        let mut id = "";
        // Accolades ouvertes : le paramètre que chacune distingue.
        let mut open: Vec<Option<&'static str>> = Vec::new();
        for line in source.lines() {
            if line.starts_with(|ch: char| ch.is_ascii_lowercase()) {
                id = word(line);
                c.ids.insert(id);
                open.clear();
            }
            if line.starts_with('#') {
                continue;
            }
            let text = line.trim_start();
            if let Some(key) = text.strip_prefix("*[").or_else(|| text.strip_prefix('['))
                && let Some(&Some(param)) = open.last()
            {
                let key = key.split(']').next().unwrap_or_default().trim();
                c.values.entry((id, param)).or_default().push(key);
            }
            for (at, ch) in line.char_indices() {
                match ch {
                    '{' => open.push(None),
                    '}' => {
                        open.pop();
                    }
                    '$' => {
                        let name = word(&line[at + 1..]);
                        c.params.insert(name);
                        let rest = line[at + 1 + name.len()..].trim_start();
                        if rest.starts_with("->")
                            && let Some(top) = open.last_mut()
                        {
                            *top = Some(name);
                        }
                    }
                    _ => {}
                }
            }
        }
        c
    }
}

fn fluent_context() -> impl Iterator<Item = &'static str> {
    ma_core::CONTEXT_PARAMS.iter().copied()
}

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| Catalog::read(fluent::FR))
}

/// L'entrée de `list` égale à `v`.
fn listed(list: &[&'static str], v: &str) -> Option<Safe> {
    list.iter().find(|x| **x == v).map(|x| Safe::from(*x))
}

/// Tables dont `tr-…` signale le CRC.
const TABLES: &[&str] = &["PAT", "CAT", "NIT", "SDT", "BAT", "EIT", "TOT", "PMT"];

/// Causes d'échec données par une constante du moteur (`lifecycle-search-rebuild-failed`).
const CAUSES: &[&str] = &["io", "store", "cancelled", "internal"];

/// Au plus tant d'octets dans une référence à une norme.
const MAX_CLAUSE: usize = 160;

/// Référence à une norme (« H.264 §A.3.3.2, table A-4 ») : chaque mot vient d'une liste fermée ou est un
/// numéro de paragraphe ou de table.
fn clause(v: &str) -> Option<Safe> {
    const WORDS: &[&str] = &[
        "ETSI", "TS", "101", "154", "ISO/IEC", "13818-1", "13818-2", "H.222.0", "H.262", "H.264",
        "H.265", "table", "tables", "annexe", "à", "et",
    ];
    let number = |w: &str| {
        let w = w.strip_prefix('§').unwrap_or(w);
        let digits = w
            .strip_prefix(|c: char| ('A'..='H').contains(&c))
            .unwrap_or(w);
        !w.is_empty()
            && w.len() <= 14
            && digits
                .split(['.', '-'])
                .all(|n| n.len() <= 2 && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let ok = !v.is_empty()
        && v.len() <= MAX_CLAUSE
        && v.split(' ')
            .map(|w| w.strip_suffix(',').unwrap_or(w))
            .all(|w| WORDS.contains(&w) || number(w));
    ok.then(|| Safe(Cow::Owned(v.to_owned())))
}

/// `master`, `variant:<n>` ou `rendition:<n>`.
fn playlist(v: &str) -> Option<Safe> {
    if v == "master" {
        return Some(Safe::from("master"));
    }
    let (kind, n) = v.split_once(':')?;
    let kind = listed(&["variant", "rendition"], kind)?;
    let n: u32 = n.parse().ok()?;
    Some(Safe::join(&kind, ":", &Safe::from(n)))
}

/// Partie décimale d'une mesure : des chiffres, trois au plus.
fn fraction(v: &str) -> Option<Safe> {
    let ok = (1..=3).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit());
    ok.then(|| Safe(Cow::Owned(v.to_owned())))
}

/// Paramètres texte écrits tels quels, dans tout message : leurs valeurs sont des constantes du
/// programme, et `check` n'en laisse passer aucune autre.
type Check = fn(&str) -> Option<Safe>;
const LISTED: &[(&str, Check)] = &[
    ("clause", clause),
    ("playlist", playlist),
    ("reconstructed", |v| listed(&["true"], v)),
    ("frac", fraction),
    ("max_frac", fraction),
    ("found_frac", fraction),
    ("expected_frac", fraction),
    ("table", |v| listed(TABLES, v)),
    // Identifiant d'un autre message.
    ("message", message_id),
    ("cause", |v| message_id(v).or_else(|| listed(CAUSES, v))),
];

fn message_id(v: &str) -> Option<Safe> {
    catalog().ids.get(v).map(|id| Safe::from(*id))
}

/// Ce qu'est une valeur remplacée : elle garde son nom fabriqué d'un message à l'autre.
fn is_url(param: &str) -> bool {
    matches!(param, "url" | "uri" | "before_uri" | "after_uri")
}

/// Schémas d'URL écrits.
const SCHEMES: &[&str] = &[
    "http", "https", "file", "ftp", "rtmp", "rtsp", "srt", "udp", "rtp", "urn", "data",
];

/// Noms fabriqués d'un fichier de diagnostic.
#[derive(Default)]
pub(crate) struct Names {
    files: HashMap<String, usize>,
    folders: HashMap<String, usize>,
    hosts: HashMap<String, usize>,
    texts: HashMap<String, usize>,
}

fn alias(of: &mut HashMap<String, usize>, kind: &'static str, v: &str) -> Safe {
    let next = of.len() + 1;
    let n = *of.entry(v.to_owned()).or_insert(next);
    Safe(Cow::Owned(format!("{kind}-{n}")))
}

impl Names {
    pub fn file(&mut self, v: &str) -> Safe {
        alias(&mut self.files, "fichier", v)
    }

    pub fn folder(&mut self, v: &str) -> Safe {
        let v = if v.len() > 1 {
            v.trim_end_matches('/')
        } else {
            v
        };
        alias(&mut self.folders, "dossier", v)
    }

    pub fn host(&mut self, v: &str) -> Safe {
        alias(&mut self.hosts, "hote", &v.to_ascii_lowercase())
    }

    pub fn text(&mut self, v: &str) -> Safe {
        alias(&mut self.texts, "texte", v)
    }

    /// Chemin local : `dossier-1/fichier-1`.
    pub fn path(&mut self, v: &str) -> Safe {
        let p = Path::new(v);
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            return self.folder(v);
        };
        let file = self.file(name);
        match p.parent().and_then(Path::to_str) {
            Some(dir) if !dir.is_empty() => Safe::join(&self.folder(dir), "/", &file),
            _ => file,
        }
    }

    /// URL : le schéma reste ; l'hôte, le dossier et le fichier ont des noms fabriqués ; des identifiants,
    /// un port et des paramètres, seule la présence est dite. Une URL illisible est un texte.
    pub fn url(&mut self, v: &str) -> Safe {
        let Ok(u) = url::Url::parse(v) else {
            if v.contains("://") || v.contains('@') {
                return self.text(v);
            }
            // Référence relative : son chemin seul.
            let end = v.find(['?', '#']).unwrap_or(v.len());
            let path = self.path(&v[..end]);
            return if end < v.len() {
                Safe::join(&path, "?", &Safe::from("parametres"))
            } else {
                path
            };
        };
        let scheme = listed(SCHEMES, u.scheme()).unwrap_or(Safe::from("autre"));
        if u.cannot_be_a_base() {
            return Safe::join(&scheme, ":", &self.text(v));
        }
        let mut out = Safe::join(&scheme, "://", &Safe::from(""));
        if !u.username().is_empty() || u.password().is_some() {
            out = Safe::join(&out, "", &Safe::from("identifiants@"));
        }
        if let Some(h) = u.host_str() {
            out = Safe::join(&out, "", &self.host(h));
        }
        if u.port().is_some() {
            out = Safe::join(&out, "", &Safe::from(":port"));
        }
        if u.path() != "/" && !u.path().is_empty() {
            out = Safe::join(&out, "/", &self.path(u.path().trim_start_matches('/')));
        }
        if u.query().is_some() || u.fragment().is_some() {
            out = Safe::join(&out, "", &Safe::from("?parametres"));
        }
        out
    }

    /// Identifiant de message, s'il est du catalogue.
    pub fn id(&mut self, id: &str) -> Safe {
        message_id(id).unwrap_or_else(|| self.text(id))
    }

    /// Nom de paramètre, s'il est du catalogue.
    pub fn param(&mut self, name: &str) -> Safe {
        match catalog().params.get(name) {
            Some(p) => Safe::from(*p),
            None => self.text(name),
        }
    }

    /// Valeur du paramètre `param` du message `id`. Un nombre est écrit ; un texte n'est écrit que si
    /// [`LISTED`] ou une phrase du catalogue le connaît pour ce paramètre ; sinon, un nom fabriqué.
    pub fn value(&mut self, id: &str, param: &str, v: &ParamValue) -> Safe {
        let t = match v {
            ParamValue::Int(i) => return Safe::from(*i),
            ParamValue::UInt(u) => return Safe::from(*u),
            ParamValue::Pid(p) => return Safe::hex(u32::from(*p), 4),
            ParamValue::Text(t) => t.as_str(),
        };
        let known = LISTED
            .iter()
            .filter(|(name, _)| *name == param)
            .find_map(|(_, check)| check(t))
            .or_else(|| {
                let c = catalog();
                let id = c.ids.get(id)?;
                listed(c.values.get(&(id, *c.params.get(param)?))?, t)
            });
        if let Some(s) = known {
            return s;
        }
        match param {
            p if is_url(p) => self.url(t),
            "host" => self.host(t),
            "dir" | "fallback" | "folder" => self.folder(t),
            "file" | "kept_as" => self.file(t),
            // `path` d'un MPD : des éléments XML, pas un fichier ; un texte lui va aussi.
            "path" if t.starts_with('/') => self.path(t),
            _ => self.text(t),
        }
    }
}

/// Codecs et formats d'échantillon écrits ; un autre code de quatre lettres vient du fichier.
const FOURCCS: &[&str] = &[
    "avc1", "avc3", "hvc1", "hev1", "dvh1", "dvhe", "dvav", "dva1", "mp2v", "mp4v", "mp4a", "ac-3",
    "ec-3", "ac-4", "Opus", "fLaC", "alac", "lpcm", "sowt", "twos", "mp3 ", ".mp3", "tx3g", "wvtt",
    "stpp", "c608", "c708", "encv", "enca", "vp08", "vp09", "av01", "tmcd", "mjp2", "apcn", "apch",
    "ap4h", "s263",
];

impl Names {
    /// Code de quatre lettres, écrit s'il est connu.
    pub fn fourcc(&mut self, v: &str) -> Safe {
        listed(FOURCCS, v).unwrap_or_else(|| self.text(v))
    }

    /// Attribut `CODECS` d'un manifeste : le format de chaque codec connu, sans son profil.
    pub fn codecs(&mut self, v: &str) -> Safe {
        let mut out: Option<Safe> = None;
        for one in v.split(',').take(8) {
            let one = one.trim();
            let c = self.fourcc(one.split('.').next().unwrap_or(one));
            out = Some(out.map_or(c.clone(), |o| Safe::join(&o, ",", &c)));
        }
        out.unwrap_or(Safe::from("none"))
    }
}

/// Distributions dont `NAME` est écrit : `/etc/os-release` est un fichier de la machine, que n'importe qui
/// peut avoir changé.
const SYSTEMS: &[&str] = &[
    "AlmaLinux",
    "Alpine Linux",
    "Arch Linux",
    "CachyOS Linux",
    "CentOS Linux",
    "CentOS Stream",
    "Debian GNU/Linux",
    "EndeavourOS",
    "Fedora Linux",
    "Garuda Linux",
    "Gentoo",
    "KDE neon",
    "Kali GNU/Linux",
    "LMDE",
    "Linux Mint",
    "Manjaro Linux",
    "NixOS",
    "Nobara Linux",
    "Oracle Linux Server",
    "Pop!_OS",
    "Red Hat Enterprise Linux",
    "Rocky Linux",
    "SLES",
    "Solus",
    "Ubuntu",
    "Void",
    "Zorin OS",
    "elementary OS",
    "openSUSE Leap",
    "openSUSE Tumbleweed",
];

/// `NAME` et `VERSION_ID` d'un `os-release` : `unknown` si absents ou hors des formes connues.
pub(crate) fn system(os_release: &str) -> (Safe, Safe) {
    let field = |key: &str| {
        os_release
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .map(|v| v.trim().trim_matches(['"', '\'']))
    };
    let name = field("NAME").and_then(|n| listed(SYSTEMS, n));
    let version = field("VERSION_ID").filter(|v| {
        (1..=16).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    });
    (
        name.unwrap_or(Safe::from("unknown")),
        version.map_or(Safe::from("unknown"), |v| Safe(Cow::Owned(v.to_owned()))),
    )
}

/// Version donnée par le binaire : ses nombres et les mots des versions de paquets. Un autre mot (nom de
/// celui qui a construit la bibliothèque, par exemple) devient `x`. Vide : `unknown`.
pub(crate) fn version(v: &str) -> Safe {
    const WORDS: &[&str] = &[
        "n", "N", "v", "a", "b", "c", "dev", "git", "rc", "alpha", "beta", "ubuntu", "build",
        "deb", "u", "dfsg", "ds", "nmu", "el", "fc", "bpo", "ppa",
    ];
    const MAX: usize = 64;
    let mut out = String::new();
    let mut rest = v;
    while let Some(c) = rest.chars().next().filter(|_| out.len() < MAX) {
        if matches!(c, '.' | '+' | '~' | '-') {
            out.push(c);
            rest = &rest[1..];
            continue;
        }
        let part = &rest[..rest.find(['.', '+', '~', '-']).unwrap_or(rest.len())];
        rest = &rest[part.len()..];
        let commit = part.strip_prefix('g').is_some_and(|h| {
            (7..=40).contains(&h.len()) && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
        if commit {
            out.push_str(part);
            continue;
        }
        let mut part = part;
        while let Some(c) = part.chars().next() {
            let digit = c.is_ascii_digit();
            let end = part
                .find(|d: char| d.is_ascii_digit() != digit)
                .unwrap_or(part.len());
            let run = &part[..end];
            out.push_str(if (digit && run.len() <= 10) || WORDS.contains(&run) {
                run
            } else {
                "x"
            });
            part = &part[end..];
        }
    }
    if out.is_empty() {
        return Safe::from("unknown");
    }
    Safe(Cow::Owned(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_trace::covers;

    const WITNESS: &str = "Zephyrin-Quolibet";

    fn text(s: &str) -> ParamValue {
        ParamValue::Text(s.to_owned())
    }

    /// Tout paramètre de tout message : un texte inconnu n'est jamais écrit, un texte connu l'est.
    #[covers("DIAG.PRIV.01")]
    #[test]
    fn every_text_param_is_masked_or_listed() {
        let c = catalog();
        assert!(
            c.ids.len() > 500 && c.params.len() > 100,
            "catalogue mal lu"
        );
        let mut names = Names::default();
        for id in &c.ids {
            for param in &c.params {
                for hostile in [
                    WITNESS.to_owned(),
                    format!("/srv/{WITNESS}/{WITNESS}.ts"),
                    format!(
                        "https://{WITNESS}:{WITNESS}@{WITNESS}.example:81/{WITNESS}?{WITNESS}#{WITNESS}"
                    ),
                    format!("H.264 §1.2, {WITNESS}"),
                    format!("variant:{WITNESS}"),
                ] {
                    let got = names.value(id, param, &text(&hostile));
                    assert!(
                        !got.as_str().to_lowercase().contains("quolibet"),
                        "{id}.{param} : {}",
                        got.as_str()
                    );
                }
            }
        }
        for ((id, param), values) in &c.values {
            for v in values {
                assert_eq!(
                    names.value(id, param, &text(v)).as_str(),
                    *v,
                    "{id}.{param}"
                );
            }
        }
        for (id, param, v) in [
            ("ts-picture-missing-unknown", "why", "clock_break"),
            (
                "vid-level-size",
                "clause",
                "H.264 §A.3.3.2, table A-4, §A.3.3.3, table A-5",
            ),
            (
                "vid-sys-aud",
                "clause",
                "ETSI TS 101 154 §5.1 à §5.7, §5.14.6",
            ),
            ("hls-malformed-attribute", "playlist", "variant:12"),
            ("buf-late", "frac", "012"),
            ("lifecycle-search-rebuild-failed", "cause", "store"),
        ] {
            assert_eq!(names.value(id, param, &text(v)).as_str(), v, "{id}.{param}");
        }
        assert_eq!(
            names
                .value("ts-cc-gap", "pid", &ParamValue::Pid(0x100))
                .as_str(),
            "0x0100"
        );
        assert!(names.id(WITNESS).as_str().starts_with("texte-"));
    }

    #[covers("DIAG.PRIV.01")]
    #[test]
    fn same_name_same_alias() {
        let mut n = Names::default();
        assert_eq!(n.file("a.ts").as_str(), "fichier-1");
        assert_eq!(n.file("b.ts").as_str(), "fichier-2");
        assert_eq!(n.path("/home/demo/a.ts").as_str(), "dossier-1/fichier-1");
        assert_eq!(n.folder("/home/demo/").as_str(), "dossier-1");
        assert_eq!(
            n.url("https://u:p@Demo-Host:81/x/b.ts?k=v").as_str(),
            "https://identifiants@hote-1:port/dossier-2/fichier-2?parametres"
        );
        assert_eq!(n.url("http://demo-host/").as_str(), "http://hote-1");
        assert_eq!(n.host("DEMO-HOST").as_str(), "hote-1");
        assert_eq!(
            n.url("x/b.ts?k=v").as_str(),
            "dossier-2/fichier-2?parametres"
        );
        assert_eq!(n.url("http://u:p@[bad/k").as_str(), "texte-1");
        assert_eq!(n.text("http://u:p@[bad/k").as_str(), "texte-1");
        assert_eq!(n.url("urn:uuid:12").as_str(), "urn:texte-2");
        assert_eq!(n.url("demo:/a.ts").as_str(), "autre:///fichier-1");
        assert_eq!(n.codecs("avc1.64001f, demo.1").as_str(), "avc1,texte-3");
    }

    #[test]
    fn versions_and_systems_keep_no_foreign_word() {
        for (given, got) in [
            ("", "unknown"),
            ("0.10.0", "0.10.0"),
            ("6.1.1-3ubuntu5", "6.1.1-3ubuntu5"),
            ("n8.0", "n8.0"),
            ("N-12345-gabc1234", "N-12345-gabc1234"),
            ("6.1-demo-host", "6.1-x-x"),
            ("7.1.git-zephyrin3", "7.1.git-x3"),
        ] {
            assert_eq!(version(given).as_str(), got);
        }
        let sys = |s| {
            let (n, v) = system(s);
            (n.as_str().to_owned(), v.as_str().to_owned())
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            sys("PRETTY_NAME=\"x\"\nNAME=\"Linux Mint\"\nVERSION_ID=\"22.1\"\n"),
            pair("Linux Mint", "22.1")
        );
        assert_eq!(
            sys("NAME=Zephyrin\nVERSION_ID=demo-host\n"),
            pair("unknown", "unknown")
        );
    }
}
