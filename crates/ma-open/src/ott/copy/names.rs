//! Noms fabriqués d'une copie locale (M8g, `COPY.NAME.01`) : rien n'est repris du serveur,
//! extension comprise ; seul l'hôte, assaini, entre dans le nom du dossier. Alphabet : `a`–`z`,
//! `0`–`9`, `-`, `_`, `.`.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use ma_dash::{DateTime, format_datetime, parse_datetime};
use url::Url;

use super::table::TABLE;

/// Longueur maximale d'un segment d'un [`LocalName`], en octets.
const MAX_SEGMENT: usize = 64;
/// Longueur maximale de l'hôte assaini dans le nom du dossier.
const MAX_HOST: usize = 60;
/// Longueur maximale d'un [`CopyName`] : hôte, « -AAAA-MM-JJ », « -n » (`u32`).
const MAX_COPY_NAME: usize = MAX_HOST + 11 + 11;

fn allowed(c: char) -> bool {
    matches!(c, 'a'..='z' | '0'..='9' | '-' | '_' | '.')
}

/// Un segment de l'alphabet, de `max` octets au plus, sans point en tête (donc ni « . » ni « .. »).
fn segment(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.starts_with('.') && s.chars().all(allowed)
}

/// Chemin relatif sous la copie : un ou deux segments de l'alphabet, 64 octets au plus chacun,
/// ni « . » ni « .. », aucun point en tête ; jamais le nom de la table.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LocalName(String);

impl LocalName {
    #[must_use]
    pub fn parse(s: &str) -> Option<LocalName> {
        if s == TABLE {
            return None;
        }
        let mut parts = s.split('/');
        let ok = |p: &str| segment(p, MAX_SEGMENT);
        let fits = parts.next().is_some_and(ok) && parts.next().is_none_or(ok);
        (fits && parts.next().is_none()).then(|| LocalName(s.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// URI relative de ce fichier depuis le manifeste `manifest` : « seg.ts », « ../a1/seg.ts ».
    #[must_use]
    pub fn from(&self, manifest: &LocalName) -> String {
        match (self.0.split_once('/'), manifest.0.split_once('/')) {
            (Some((here, file)), Some((there, _))) if here == there => file.to_owned(),
            (_, Some(_)) => format!("../{}", self.0),
            (_, None) => self.0.clone(),
        }
    }
}

/// Date d'une copie, « AAAA-MM-JJ ».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyDate(String);

impl CopyDate {
    /// Date locale donnée par l'interface, en forme stricte.
    #[must_use]
    pub fn parse(s: &str) -> Option<CopyDate> {
        if s.len() != 10 {
            return None;
        }
        // Relu par le calendrier de `ma-dash` : un jour hors du mois ne revient pas tel quel.
        let t = parse_datetime(&format!("{s}T00:00:00Z")).ok()?;
        format_datetime(t)
            .starts_with(s)
            .then(|| CopyDate(s.to_owned()))
    }

    /// Repli pour un client qui n'envoie pas de date : date UTC de l'instant `unix_ns`, borné aux
    /// années 1970 à 9999.
    #[must_use]
    pub fn utc(unix_ns: i128) -> CopyDate {
        const LAST_NS: i128 = 253_402_300_799 * 1_000_000_000;
        let mut s = format_datetime(DateTime {
            unix_ns: unix_ns.clamp(0, LAST_NS),
        });
        s.truncate(10);
        CopyDate(s)
    }
}

/// Nom du dossier d'une copie : un segment de l'alphabet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyName(String);

impl CopyName {
    /// `<hôte assaini>-<date>` ; port explicite compris, `copie` s'il ne reste rien de l'hôte.
    #[must_use]
    pub fn new(url: &Url, date: &CopyDate) -> CopyName {
        let mut host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        if let Some(port) = url.port() {
            host = format!("{host}:{port}");
        }
        let mut host: String = host
            .chars()
            .map(|c| if allowed(c) { c } else { '-' })
            .collect();
        let edge = |c| c == '-' || c == '.';
        host = host.trim_start_matches(edge).to_owned();
        host.truncate(MAX_HOST);
        let host = match host.trim_end_matches(edge) {
            "" => "copie",
            h => h,
        };
        CopyName(format!("{host}-{}", date.0))
    }

    /// Relit un nom de dossier reçu de l'extérieur.
    #[must_use]
    pub fn parse(s: &str) -> Option<CopyName> {
        segment(s, MAX_COPY_NAME).then(|| CopyName(s.to_owned()))
    }

    /// Ce nom, suivi de « -n » (nom pris ; `n` ≥ 2).
    #[must_use]
    pub fn numbered(&self, n: u32) -> CopyName {
        let suffix = format!("-{n}");
        let mut name = self.0.clone();
        name.truncate(MAX_COPY_NAME - suffix.len());
        name.push_str(&suffix);
        CopyName(name)
    }

    /// Ce nom, puis ceux à essayer s'il est pris : « -2 », « -3 »… Un nom qui porte déjà un numéro
    /// après sa date continue de là.
    pub(super) fn tries(&self) -> impl Iterator<Item = CopyName> {
        let numbered = self.0.rsplit_once('-').and_then(|(base, n)| {
            let date = base.get(base.len().checked_sub(10)?..)?;
            let n: u32 = n.parse().ok().filter(|n| *n >= 2)?;
            CopyDate::parse(date).map(|_| (CopyName(base.to_owned()), n))
        });
        let (base, n) = numbered.unwrap_or_else(|| (self.clone(), 1));
        let next = (n.saturating_add(1)..=u32::MAX).map(move |n| base.numbered(n));
        std::iter::once(self.clone()).chain(next)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Groupe d'un dossier de la copie, dit par sa lettre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Video,
    Audio,
    IFrame,
    Text,
    Image,
    Other,
}

impl Group {
    fn letter(self) -> char {
        match self {
            Group::Video => 'v',
            Group::Audio => 'a',
            Group::IFrame => 'i',
            Group::Text => 't',
            Group::Image => 'm',
            Group::Other => 'o',
        }
    }
}

/// Type d'un fichier copié : il en donne l'extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    Ts,
    Segment,
    Mp4,
    Aac,
    Ac3,
    Eac3,
    Mp3,
    Vtt,
    Ttml,
    WebM,
    Jpeg,
    Png,
    Other,
}

/// Types reconnus à l'extension d'une adresse ([`Media::Other`] n'en est pas).
const KNOWN: [Media; 12] = [
    Media::Ts,
    Media::Segment,
    Media::Mp4,
    Media::Aac,
    Media::Ac3,
    Media::Eac3,
    Media::Mp3,
    Media::Vtt,
    Media::Ttml,
    Media::WebM,
    Media::Jpeg,
    Media::Png,
];

impl Media {
    #[must_use]
    pub fn ext(self) -> &'static str {
        match self {
            Media::Ts => "ts",
            Media::Segment => "m4s",
            Media::Mp4 => "mp4",
            Media::Aac => "aac",
            Media::Ac3 => "ac3",
            Media::Eac3 => "eac3",
            Media::Mp3 => "mp3",
            Media::Vtt => "vtt",
            Media::Ttml => "ttml",
            Media::WebM => "webm",
            Media::Jpeg => "jpg",
            Media::Png => "png",
            Media::Other => "bin",
        }
    }

    /// Type d'après la tête d'un fichier ; une étiquette ID3 (flux audio tassé) est sautée.
    pub fn of_head(b: &[u8]) -> Option<Media> {
        if let [b'I', b'D', b'3', _, _, flags, a, b1, c, d, ..] = *b {
            let size = [a, b1, c, d]
                .iter()
                .fold(0usize, |n, &x| (n << 7) | usize::from(x & 0x7f));
            let footer = if flags & 0x10 != 0 { 10 } else { 0 };
            return b.get(10 + size + footer..).and_then(Media::of_frame);
        }
        // TS de 188 octets, ou de 192 (M2TS) : un paquet entier au moins, et la synchronisation se
        // répète. Une tête courte en « G » n'en est pas une.
        let synced = |first: usize, step: usize| {
            b.len() >= step
                && b.get(first) == Some(&0x47)
                && (1..3).all(|i| b.get(first + i * step).is_none_or(|&x| x == 0x47))
        };
        if synced(0, 188) || synced(4, 192) {
            return Some(Media::Ts);
        }
        match b.get(4..8) {
            Some(b"moof" | b"styp" | b"sidx" | b"emsg" | b"prft" | b"mdat" | b"free" | b"skip") => {
                return Some(Media::Segment);
            }
            Some(b"ftyp" | b"moov") => return Some(Media::Mp4),
            _ => {}
        }
        let text = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
        if text.starts_with(b"WEBVTT") {
            Some(Media::Vtt)
        } else if text.starts_with(b"<")
            && text
                .windows(4)
                .any(|w| matches!(w, [b'<', b't', b't', x] if x.is_ascii_whitespace() || b">:/".contains(x)))
        {
            Some(Media::Ttml)
        } else if b.starts_with(b"\x1a\x45\xdf\xa3") {
            Some(Media::WebM)
        } else if b.starts_with(b"\xff\xd8\xff") {
            Some(Media::Jpeg)
        } else if b.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Media::Png)
        } else {
            Media::of_frame(b)
        }
    }

    /// Trame audio en tête : ADTS, MPEG audio, AC-3 ou E-AC-3.
    fn of_frame(b: &[u8]) -> Option<Media> {
        match *b {
            [0x0b, 0x77, _, _, _, bsid, ..] => match bsid >> 3 {
                0..=10 => Some(Media::Ac3),
                11..=16 => Some(Media::Eac3),
                _ => None,
            },
            [0xff, x, ..] if x & 0xf6 == 0xf0 => Some(Media::Aac),
            // Couche, débit et fréquence non réservés.
            [0xff, x, y, ..]
                if x & 0xe0 == 0xe0 && x & 0x06 != 0 && y >> 4 != 0x0f && y & 0x0c != 0x0c =>
            {
                Some(Media::Mp3)
            }
            _ => None,
        }
    }

    /// Type annoncé par un MPD (`@mimeType`, `@codecs`). Sans `@mimeType`, des codecs seuls disent
    /// un segment MP4.
    #[must_use]
    pub fn of_mime(mime: Option<&str>, codecs: Option<&str>) -> Media {
        let Some(mime) = mime else {
            return if codecs.is_some() {
                Media::Segment
            } else {
                Media::Other
            };
        };
        let kind = mime.split(';').next().unwrap_or(mime).trim();
        match kind.to_ascii_lowercase().as_str() {
            "video/mp2t" | "audio/mp2t" => Media::Ts,
            "video/mp4" | "audio/mp4" | "application/mp4" => Media::Segment,
            "video/webm" | "audio/webm" => Media::WebM,
            "audio/aac" | "audio/aacp" => Media::Aac,
            "audio/ac3" => Media::Ac3,
            "audio/eac3" => Media::Eac3,
            "audio/mpeg" => Media::Mp3,
            "text/vtt" => Media::Vtt,
            "application/ttml+xml" => Media::Ttml,
            "image/jpeg" => Media::Jpeg,
            "image/png" => Media::Png,
            _ => Media::Other,
        }
    }

    /// Type d'après l'extension d'un nom déjà donné.
    #[must_use]
    pub fn of_name(n: &LocalName) -> Option<Media> {
        let (_, ext) = n.as_str().rsplit_once('.')?;
        KNOWN.into_iter().find(|m| m.ext() == ext)
    }

    /// Extension de l'adresse, si elle est dans la liste fermée.
    #[must_use]
    pub fn of_url(u: &Url) -> Option<Media> {
        let (_, ext) = u.path_segments()?.next_back()?.rsplit_once('.')?;
        KNOWN
            .into_iter()
            .find(|m| m.ext().eq_ignore_ascii_case(ext))
    }
}

/// Place d'un fichier dans son dossier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Init,
    Segment,
    /// Modèle DASH en `$Number$`.
    Numbered(u64),
    /// Modèle DASH en `$Time$`.
    Timed(u64),
    Whole,
}

/// Adresse comparée sans son fragment.
fn key(url: &Url) -> String {
    let mut url = url.clone();
    url.set_fragment(None);
    url.into()
}

/// Attribue un nom par adresse ; amorcé par une table, il garde tous ses noms. Sans `Debug` : les
/// adresses peuvent porter des identifiants.
#[derive(Default)]
pub struct Names {
    /// Premier nom de chaque adresse.
    first: HashMap<String, LocalName>,
    /// Adresse de chaque nom donné : jamais deux adresses sous un même fichier.
    owner: HashMap<LocalName, String>,
    /// Rangs de dossier donnés, chacun avec un rang suivant à essayer.
    folders: HashMap<(char, u64), u64>,
    /// Prochain rang à essayer, par dossier et famille de noms.
    next: HashMap<String, u64>,
}

impl Names {
    #[must_use]
    pub fn new() -> Names {
        Names::default()
    }

    pub fn seeded(entries: impl Iterator<Item = (Url, LocalName)>) -> Names {
        let mut names = Names::new();
        for (url, name) in entries {
            let url = key(&url);
            names.owner.insert(name.clone(), url.clone());
            names.first.entry(url).or_insert(name);
        }
        names
    }

    /// Premier nom de `url`, s'il en a un.
    #[must_use]
    pub fn get(&self, url: &Url) -> Option<&LocalName> {
        self.first.get(&key(url))
    }

    /// Vrai si `name` est donné à une autre adresse que `url`.
    #[must_use]
    pub fn taken(&self, name: &str, url: &Url) -> bool {
        let owner = LocalName::parse(name).and_then(|n| self.owner.get(&n));
        owner.is_some_and(|o| *o != key(url))
    }

    /// Dossier du groupe au rang `rank` (« v1 ») ; déjà donné : le rang libre suivant. Les dossiers
    /// d'une table ne sont pas « donnés » : élargir un choix retrouve les mêmes.
    ///
    /// L'appelant réserve donc les dossiers de **toutes** les playlists et de tous les modèles, dans
    /// l'ordre du manifeste, choisis ou non : sinon un autre choix décalerait les suivants.
    pub fn folder(&mut self, group: Group, rank: u32) -> String {
        let letter = group.letter();
        let mut free = u64::from(rank);
        let mut passed = Vec::new();
        while let Some(&next) = self.folders.get(&(letter, free)) {
            passed.push(free);
            free = next;
        }
        // Chemin raccourci : un rang redemandé ne reparcourt pas les dossiers donnés.
        for p in passed {
            self.folders.insert((letter, p), free);
        }
        self.folders.insert((letter, free), free + 1);
        format!("{letter}{free}")
    }

    /// Nom de `url`, à ranger dans `folder` (vide : la racine ; sinon un nom de [`Names::folder`]).
    ///
    /// [`Role::Init`], [`Role::Segment`] et [`Role::Whole`] : une adresse garde son premier nom.
    /// [`Role::Numbered`] et [`Role::Timed`] : le nom est celui que le modèle réécrit désigne, à la
    /// lettre ; une adresse en a un par numéro. `None` si ce nom est tenu par une autre adresse :
    /// le modèle ne peut pas désigner ce fichier. Les autres rôles rendent toujours un nom.
    pub fn name(&mut self, folder: &str, role: Role, media: Media, url: &Url) -> Option<LocalName> {
        debug_assert!(folder.is_empty() || segment(folder, MAX_SEGMENT));
        let url = key(url);
        let dir = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let name = match role {
            Role::Numbered(n) => self.exact(format!("{dir}seg-{n:05}.{}", media.ext()), &url)?,
            Role::Timed(t) => self.exact(format!("{dir}seg-{t}.{}", media.ext()), &url)?,
            _ => match self.first.get(&url) {
                Some(name) => return Some(name.clone()),
                None => self.fresh(&dir, role, media, &url),
            },
        };
        self.first.entry(url).or_insert_with(|| name.clone());
        Some(name)
    }

    /// Le nom `name`, s'il est libre ou déjà à `url`.
    fn exact(&mut self, name: String, url: &str) -> Option<LocalName> {
        let name = LocalName(name);
        let owner = self
            .owner
            .entry(name.clone())
            .or_insert_with(|| url.to_owned());
        (owner == url).then_some(name)
    }

    /// Nom libre d'un init, d'un segment dans l'ordre d'arrivée ou d'un fichier entier.
    fn fresh(&mut self, dir: &str, role: Role, media: Media, url: &str) -> LocalName {
        let (stem, ext) = match role {
            // Un init suit le contenu en WebM et en TS, sinon c'est un MP4.
            Role::Init => match media {
                Media::WebM | Media::Ts => ("init", media.ext()),
                _ => ("init", Media::Mp4.ext()),
            },
            Role::Segment => ("seg", media.ext()),
            _ => ("media", media.ext()),
        };
        let next = self.next.entry(format!("{dir}{stem}.{ext}")).or_insert(1);
        loop {
            let i = *next;
            *next += 1;
            let file = match role {
                Role::Segment => format!("{stem}-{i:05}.{ext}"),
                _ if i == 1 => format!("{stem}.{ext}"),
                _ => format!("{stem}-{i}.{ext}"),
            };
            let name = LocalName(format!("{dir}{file}"));
            if let Entry::Vacant(free) = self.owner.entry(name.clone()) {
                free.insert(url.to_owned());
                return name;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use ma_trace::covers;
    use url::Url;

    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn name(s: &str) -> LocalName {
        LocalName::parse(s).unwrap()
    }

    fn date() -> CopyDate {
        CopyDate::parse("2026-12-29").unwrap()
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn folder_name_from_host_and_date() {
        let d = date();
        assert_eq!(
            CopyName::new(&u("https://CDN.Exemple.invalid:8443/x"), &d).as_str(),
            "cdn.exemple.invalid-8443-2026-12-29"
        );
        assert_eq!(
            CopyName::new(&u("http://[2001:db8::1]/x"), &d).as_str(),
            "2001-db8--1-2026-12-29"
        );
        // Rien ne reste de l'hôte : « copie ». Hôte long : 60 octets au plus.
        assert_eq!(
            CopyName::new(&u("file:///x"), &d).as_str(),
            "copie-2026-12-29"
        );
        let long = format!("http://{}.invalid/x", "a".repeat(59));
        assert_eq!(
            CopyName::new(&u(&long), &d).as_str(),
            format!("{}-2026-12-29", "a".repeat(59))
        );
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn folder_name_is_read_back_and_numbered() {
        let long = format!("http://{}:8443/x", "a".repeat(200));
        for url in ["http://exemple.invalid/x", long.as_str()] {
            let n = CopyName::new(&u(url), &date());
            for m in [n.numbered(2), n.numbered(u32::MAX), n.clone()] {
                assert_eq!(CopyName::parse(m.as_str()), Some(m.clone()));
            }
            assert_eq!(n.numbered(3).as_str(), format!("{}-3", n.as_str()));
        }
        for bad in ["", ".", "..", "a/b", ".x", "A", "x y", &"a".repeat(83)] {
            assert!(CopyName::parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn date_is_strict() {
        for bad in [
            "",
            "2026-1-2",
            "2026-13-01",
            "2026-02-30",
            "../2026",
            "2026-12-29T",
            "+026-12-29",
            "2026/12/29",
            "2026-12-é",
        ] {
            assert!(CopyDate::parse(bad).is_none(), "{bad:?}");
        }
        assert!(CopyDate::parse("2028-02-29").is_some());
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn utc_date_of_an_instant() {
        let url = u("http://h.invalid/");
        let day = |ns| CopyName::new(&url, &CopyDate::utc(ns)).as_str().to_owned();
        assert_eq!(day(0), "h.invalid-1970-01-01");
        assert_eq!(day(86_400 * 1_000_000_000 - 1), "h.invalid-1970-01-01");
        assert_eq!(day(i128::MIN), "h.invalid-1970-01-01");
        assert_eq!(day(i128::MAX), "h.invalid-9999-12-31");
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn local_names_are_restricted() {
        for bad in [
            "", ".", "..", "../x", "a/../b", "/x", "a//b", "a/b/c", "A.ts", "x y", "x#1", "x?1",
            "é", "a\\b", ".cache", "a\nb", "a/", "a/.b",
        ] {
            assert!(LocalName::parse(bad).is_none(), "{bad:?}");
        }
        assert!(LocalName::parse(&"a".repeat(65)).is_none());
        // Le nom de la table lui-même ; son original sous « origine/ » n'en est pas un.
        assert!(LocalName::parse("correspondance.txt").is_none());
        name("origine/correspondance.txt");
        name("origine/master.m3u8");
        let two = format!("{0}/{0}", "a".repeat(64));
        assert_eq!(name(&two).as_str(), two);
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn relative_uri_from_a_manifest() {
        assert_eq!(
            name("a1/seg-00001.ts").from(&name("v2/index.m3u8")),
            "../a1/seg-00001.ts"
        );
        assert_eq!(
            name("v2/seg-00001.ts").from(&name("v2/index.m3u8")),
            "seg-00001.ts"
        );
        assert_eq!(
            name("v2/index.m3u8").from(&name("master.m3u8")),
            "v2/index.m3u8"
        );
        assert_eq!(name("seg.ts").from(&name("v2/index.m3u8")), "../seg.ts");
        assert_eq!(name("seg.ts").from(&name("index.m3u8")), "seg.ts");
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn folders_follow_group_and_rank() {
        let mut n = Names::new();
        let all = [
            (Group::Video, "v1"),
            (Group::Audio, "a1"),
            (Group::IFrame, "i1"),
            (Group::Text, "t1"),
            (Group::Image, "m1"),
            (Group::Other, "o1"),
        ];
        for (g, want) in all {
            assert_eq!(n.folder(g, 1), want);
        }
        assert_eq!(n.folder(Group::Video, 3), "v3");
        assert_eq!(n.folder(Group::Video, 1), "v2");
        assert_eq!(n.folder(Group::Video, 1), "v4");
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn names_by_role() {
        let mut n = Names::new();
        let mut at = |folder: &str, role, media, url: &str| {
            n.name(folder, role, media, &u(url))
                .unwrap()
                .as_str()
                .to_owned()
        };
        let h = "http://h.invalid/";
        let url = |p: &str| format!("{h}{p}");
        assert_eq!(
            at("v1", Role::Init, Media::Segment, &url("i")),
            "v1/init.mp4"
        );
        assert_eq!(
            at("v1", Role::Init, Media::Segment, &url("j")),
            "v1/init-2.mp4"
        );
        assert_eq!(
            at("v1", Role::Segment, Media::Segment, &url("a")),
            "v1/seg-00001.m4s"
        );
        assert_eq!(
            at("v1", Role::Segment, Media::Segment, &url("b")),
            "v1/seg-00002.m4s"
        );
        assert_eq!(
            at("a1", Role::Segment, Media::Ts, &url("c")),
            "a1/seg-00001.ts"
        );
        assert_eq!(
            at("v2", Role::Timed(0), Media::Ts, &url("t")),
            "v2/seg-0.ts"
        );
        assert_eq!(
            at("v2", Role::Timed(900_000), Media::Ts, &url("t2")),
            "v2/seg-900000.ts"
        );
        assert_eq!(at("v3", Role::Whole, Media::Mp4, &url("w")), "v3/media.mp4");
        assert_eq!(
            at("v3", Role::Whole, Media::Mp4, &url("x")),
            "v3/media-2.mp4"
        );
        assert_eq!(at("", Role::Segment, Media::Ts, &url("r")), "seg-00001.ts");
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn same_url_same_name() {
        let mut n = Names::new();
        let mut at =
            |folder: &str, role, url: &str| n.name(folder, role, Media::Ts, &u(url)).unwrap();
        let first = at("v1", Role::Segment, "http://h.invalid/s.ts");
        assert_eq!(at("v1", Role::Segment, "http://h.invalid/s.ts"), first);
        // Autre dossier, autre rôle, fragment : la ressource garde son premier nom.
        assert_eq!(at("v2", Role::Whole, "http://h.invalid/s.ts#t=1"), first);
        // La requête compte.
        assert_ne!(at("v1", Role::Segment, "http://h.invalid/s.ts?x=1"), first);
        // Numéro et temps : un nom par dossier.
        let numbered = at("v3", Role::Numbered(4), "http://h.invalid/s.ts");
        assert_eq!(numbered.as_str(), "v3/seg-00004.ts");
        assert_eq!(
            at("v3", Role::Numbered(4), "http://h.invalid/s.ts#a"),
            numbered
        );
        let timed = at("v4", Role::Timed(12), "http://h.invalid/s.ts");
        assert_eq!(timed.as_str(), "v4/seg-12.ts");
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn seeded_names_never_change() {
        let entries = [
            (u("http://h.invalid/a#f"), name("v1/seg-00001.ts")),
            (u("http://h.invalid/b"), name("v1/seg-00003.ts")),
            (u("http://h.invalid/i"), name("v1/init.ts")),
            (u("http://h.invalid/n"), name("v2/seg-00007.ts")),
            // Même adresse sous deux dossiers (deux modèles).
            (u("http://h.invalid/n"), name("v3/seg-00001.ts")),
        ];
        let mut n = Names::seeded(entries.into_iter());
        // Un dossier amorcé reste celui de son groupe et de son rang : élargir ne renomme rien.
        assert_eq!(n.folder(Group::Video, 1), "v1");
        let mut at = |folder: &str, role, url: &str| {
            n.name(folder, role, Media::Ts, &u(url))
                .map(|name| name.as_str().to_owned())
        };
        let h = |p: &str| format!("http://h.invalid/{p}");
        assert_eq!(
            at("v1", Role::Segment, &h("a")).as_deref(),
            Some("v1/seg-00001.ts")
        );
        assert_eq!(
            at("v1", Role::Segment, &h("b")).as_deref(),
            Some("v1/seg-00003.ts")
        );
        assert_eq!(
            at("v2", Role::Numbered(7), &h("n")).as_deref(),
            Some("v2/seg-00007.ts")
        );
        assert_eq!(
            at("v3", Role::Numbered(1), &h("n")).as_deref(),
            Some("v3/seg-00001.ts")
        );
        // Les nouvelles adresses ne prennent aucun nom amorcé.
        assert_eq!(
            at("v1", Role::Segment, &h("c")).as_deref(),
            Some("v1/seg-00002.ts")
        );
        assert_eq!(
            at("v1", Role::Segment, &h("d")).as_deref(),
            Some("v1/seg-00004.ts")
        );
        assert_eq!(
            at("v1", Role::Init, &h("j")).as_deref(),
            Some("v1/init-2.ts")
        );
        assert_eq!(at("v2", Role::Numbered(7), &h("o")), None);
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn numbered_names_match_the_template() {
        let template = ma_dash::Template::parse("seg-$Number%05d$.ts").unwrap();
        let mut n = Names::new();
        for (number, want) in [(7, "seg-00007.ts"), (1_234_567, "seg-1234567.ts")] {
            let url = u(&format!("http://h.invalid/{number}"));
            let got = n
                .name("v1", Role::Numbered(number), Media::Ts, &url)
                .unwrap();
            assert_eq!(got.as_str(), format!("v1/{want}"));
            assert_eq!(template.expand("r", number, 0, 0).as_deref(), Some(want));
        }
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn model_names_follow_the_number_even_on_one_url() {
        let mut n = Names::new();
        // `$Number$/../seg.m4s`, `video.mp4#$Number$` : une seule adresse, un nom par numéro.
        let url = u("http://h.invalid/video.mp4");
        let init = n.name("v1", Role::Init, Media::Segment, &url).unwrap();
        assert_eq!(init.as_str(), "v1/init.mp4");
        for (number, want) in [(1, "v1/seg-00001.m4s"), (2, "v1/seg-00002.m4s")] {
            let mut at = url.clone();
            at.set_fragment(Some(&number.to_string()));
            let got = n.name("v1", Role::Numbered(number), Media::Segment, &at);
            assert_eq!(got.unwrap().as_str(), want);
        }
        let t = n.name("v1", Role::Timed(9), Media::Segment, &url).unwrap();
        assert_eq!(t.as_str(), "v1/seg-9.m4s");
        assert_eq!(n.name("v1", Role::Init, Media::Segment, &url), Some(init));
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn model_name_held_by_another_url_is_told() {
        let mut n = Names::new();
        let a = u("http://h.invalid/a");
        let b = u("http://h.invalid/b");
        let first = n.name("v1", Role::Numbered(1), Media::Ts, &a);
        assert_eq!(n.name("v1", Role::Numbered(1), Media::Ts, &b), None);
        assert_eq!(n.name("v1", Role::Numbered(1), Media::Ts, &a), first);
        // Tenu par un nom d'arrivée : de même.
        let c = u("http://h.invalid/c");
        let arrival = n.name("v2", Role::Segment, Media::Ts, &a);
        assert_eq!(arrival, first);
        let arrival = n.name("v2", Role::Segment, Media::Ts, &c).unwrap();
        assert_eq!(arrival.as_str(), "v2/seg-00001.ts");
        assert_eq!(n.name("v2", Role::Numbered(1), Media::Ts, &b), None);
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn init_extension_follows_the_content() {
        let mut n = Names::new();
        for (i, (media, want)) in [
            (Media::WebM, "v1/init.webm"),
            (Media::Ts, "v1/init.ts"),
            (Media::Segment, "v1/init.mp4"),
            (Media::Mp4, "v1/init-2.mp4"),
            (Media::Other, "v1/init-3.mp4"),
            (Media::WebM, "v1/init-2.webm"),
        ]
        .into_iter()
        .enumerate()
        {
            let url = u(&format!("http://h.invalid/{i}"));
            let got = n.name("v1", Role::Init, media, &url).unwrap();
            assert_eq!(got.as_str(), want);
        }
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn repeated_rank_stays_linear() {
        let mut n = Names::new();
        for rank in 1..=100_000 {
            assert_eq!(n.folder(Group::Video, 1), format!("v{rank}"));
        }
        assert_eq!(n.folder(Group::Video, 2), "v100001");
        assert_eq!(n.folder(Group::Audio, 2), "a2");
    }

    /// Générateur à graine (`SplitMix64`).
    fn draw(state: &mut u64, below: usize) -> usize {
        *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        usize::try_from((z ^ (z >> 31)) % below as u64).unwrap()
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn hostile_urls_leave_no_trace() {
        const PIECES: [&str; 14] = [
            "..",
            ".",
            "/",
            "#",
            "?",
            "&",
            "$$",
            "é",
            "名",
            "%2e%2e%2f",
            "\\",
            " ",
            "ZZ",
            ":",
        ];
        let seed = 0x4d38_6700_u64;
        let mut s = seed;
        let mut n = Names::new();
        let folder = n.folder(Group::Video, 1);
        let mut urls = HashSet::new();
        let mut names = HashSet::new();
        for i in 0..10_000 {
            let mut path = String::new();
            for _ in 0..=draw(&mut s, 6) {
                path.push_str(PIECES[draw(&mut s, PIECES.len())]);
            }
            if i % 500 == 0 {
                path.push_str(&"Q".repeat(4096));
            }
            // Le rang rend l'adresse unique, sans la sortir de sa requête ou de son chemin.
            let mut url = u(&format!("http://h.invalid/{path}"));
            url.query_pairs_mut().append_pair("i", &i.to_string());
            urls.insert(url.clone());
            let media = Media::of_url(&url).unwrap_or(Media::Other);
            let number = u64::try_from(i).unwrap();
            let role = [
                Role::Init,
                Role::Segment,
                Role::Numbered(number),
                Role::Timed(number),
                Role::Whole,
            ][draw(&mut s, 5)];
            // Un nom de modèle peut être tenu par un « seg-n » d'arrivée : l'appelant le sait.
            let Some(got) = n.name(&folder, role, media, &url) else {
                assert!(matches!(role, Role::Numbered(_)), "graine {seed}");
                urls.remove(&url);
                continue;
            };
            assert_eq!(
                LocalName::parse(got.as_str()),
                Some(got.clone()),
                "graine {seed}"
            );
            assert!(got.as_str().starts_with("v1/"), "{}", got.as_str());
            names.insert(got);
        }
        assert_eq!(names.len(), urls.len(), "graine {seed}");
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn extensions() {
        use Media::*;
        let all = [
            Ts, Segment, Mp4, Aac, Ac3, Eac3, Mp3, Vtt, Ttml, WebM, Jpeg, Png, Other,
        ];
        assert_eq!(
            all.map(Media::ext).join(" "),
            "ts m4s mp4 aac ac3 eac3 mp3 vtt ttml webm jpg png bin"
        );
        for m in all {
            let url = u(&format!("http://h.invalid/a.b/x.{}?y=z.ts", m.ext()));
            assert_eq!(Media::of_url(&url), (m != Other).then_some(m));
        }
        assert_eq!(Media::of_url(&u("http://h.invalid/X.M4S")), Some(Segment));
        for none in [
            "http://h.invalid/x.exe",
            "http://h.invalid/ts",
            "http://h.ts/",
        ] {
            assert_eq!(Media::of_url(&u(none)), None, "{none}");
        }
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn media_from_head() {
        let mut ts = vec![0u8; 400];
        (ts[0], ts[188], ts[376]) = (0x47, 0x47, 0x47);
        let mp4 = |kind: &[u8]| [&[0, 0, 0, 24], kind, &[0; 16]].concat();
        // Étiquette ID3 (horodatage d'un flux audio tassé), 4 octets de corps.
        let id3 = |tail: &[u8]| [b"ID3\x04\0\0\0\0\0\x04".as_slice(), &[0; 4], tail].concat();
        let cases: [(Vec<u8>, Media); 16] = [
            (ts.clone(), Media::Ts),
            (vec![0xff, 0xf1, 0x50, 0x80, 0, 0, 0], Media::Aac),
            (id3(&[0xff, 0xf1, 0x50, 0x80]), Media::Aac),
            (vec![0x0b, 0x77, 0, 0, 0, 0x40, 0], Media::Ac3),
            (vec![0x0b, 0x77, 0, 0, 0, 0x80, 0], Media::Eac3),
            (vec![0xff, 0xfb, 0x90, 0x00], Media::Mp3),
            (mp4(b"moof"), Media::Segment),
            (mp4(b"styp"), Media::Segment),
            (mp4(b"ftyp"), Media::Mp4),
            (b"WEBVTT\n\n".to_vec(), Media::Vtt),
            (b"\xef\xbb\xbfWEBVTT".to_vec(), Media::Vtt),
            (
                b"<?xml version=\"1.0\"?><tt xml:lang=\"fr\">".to_vec(),
                Media::Ttml,
            ),
            (vec![0x1a, 0x45, 0xdf, 0xa3], Media::WebM),
            (vec![0xff, 0xd8, 0xff, 0xe0], Media::Jpeg),
            (b"\x89PNG\r\n\x1a\n".to_vec(), Media::Png),
            (id3(&[0x0b, 0x77, 0, 0, 0, 0x40]), Media::Ac3),
        ];
        for (head, want) in cases {
            assert_eq!(Media::of_head(&head), Some(want), "{head:02x?}");
        }
        for space in [" ", "\t", "\n", "\r"] {
            let head = format!("<tt{space}xmlns=\"x\">");
            assert_eq!(
                Media::of_head(head.as_bytes()),
                Some(Media::Ttml),
                "{space:?}"
            );
        }
        for kind in [b"free", b"skip", b"mdat"] {
            assert_eq!(Media::of_head(&mp4(kind)), Some(Media::Segment));
        }
        assert_eq!(Media::of_head(&ts[..188]), Some(Media::Ts));
        ts[188] = 0;
        for head in [
            b"G".to_vec(),
            b"GIF89a".to_vec(),
            [b"\0\0\0\0G".as_slice(), &[0; 8]].concat(),
            ts,
            Vec::new(),
            vec![0xff],
            b"<html><body>".to_vec(),
            b"#EXTM3U".to_vec(),
            b"ID3\x04\0\0\x7f\x7f\x7f\x7f".to_vec(),
        ] {
            assert_eq!(Media::of_head(&head), None, "{head:02x?}");
        }
    }

    #[test]
    #[covers("COPY.NAME.01")]
    fn media_from_mime() {
        let of = |m, c| Media::of_mime(m, c);
        assert_eq!(of(Some("video/mp4"), Some("avc1.64001f")), Media::Segment);
        assert_eq!(of(Some("application/mp4"), Some("stpp")), Media::Segment);
        assert_eq!(of(None, Some("mp4a.40.2")), Media::Segment);
        assert_eq!(of(Some("Video/MP2T"), None), Media::Ts);
        assert_eq!(of(Some("video/webm; codecs=vp9"), None), Media::WebM);
        assert_eq!(of(Some("audio/webm"), Some("opus")), Media::WebM);
        assert_eq!(of(Some("text/vtt"), None), Media::Vtt);
        assert_eq!(of(Some("application/ttml+xml"), None), Media::Ttml);
        assert_eq!(of(Some("image/jpeg"), None), Media::Jpeg);
        assert_eq!(of(Some("image/png"), None), Media::Png);
        assert_eq!(of(Some("audio/aac"), None), Media::Aac);
        assert_eq!(of(Some("audio/ac3"), None), Media::Ac3);
        assert_eq!(of(Some("audio/eac3"), None), Media::Eac3);
        assert_eq!(of(Some("audio/mpeg"), None), Media::Mp3);
        assert_eq!(
            of(Some("application/x-inconnu"), Some("avc1")),
            Media::Other
        );
        assert_eq!(of(None, None), Media::Other);
    }
}
