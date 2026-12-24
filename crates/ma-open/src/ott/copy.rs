//! Copie locale d'un contenu OTT (M8c, `NET.DL.02` ; réutilisée par M8d pour DASH, `NET.DL.03`) :
//! playlists et segments rapatriés sous `<destination>/<hôte>/<chemin du serveur>`, pour que les
//! URI relatives restent valables.
//!
//! - **Plan** ([`plan_hls`]) : le maître et les playlists médias choisies (variantes, rendus
//!   audio des groupes de ces variantes, playlists I-frame), lus une fois en parallèle
//!   ([`super::NET_CONNECTIONS`] requêtes au plus) ; chaque ressource une fois (une ressource lue
//!   par plages, `EXT-X-BYTERANGE`, est téléchargée entière) ; les URI de clé
//!   (`EXT-X-KEY`, `EXT-X-SESSION-KEY`) ne sont jamais téléchargées.
//! - **Réécriture** ([`rewrite_playlist`]) : une URI relative dont la résolution locale (depuis
//!   le dossier de la playlist copiée) désigne la même ressource que sa résolution distante est
//!   gardée telle quelle ; une URI absolue, d'un autre hôte, ou à chemin absolu devient un chemin
//!   relatif vers `<hôte>/…` ; une URI qui reste distante (clé, données de session, LL-HLS)
//!   devient absolue. Seule l'URI change dans sa ligne : le nombre et l'ordre des lignes restent.
//!   La playlist d'origine est gardée en `<nom>.orig` quand elle change.
//! - **Refus** (Ruling 11 de M8a, point d'attention 7) : une URI qui désigne un fichier local
//!   (`file:`, tout schéma autre que `http(s)`), ou une URI relative qui remonte au-dessus de la
//!   racine du serveur (`../../x.ts` : la résolution distante l'a ramenée à la racine, la
//!   résolution locale sortirait de la destination), n'est jamais téléchargée : elle est comptée
//!   absente et sa ligne reçoit [`REFUSED_URI`]. Aucun chemin local ne sort de la destination
//!   ([`safe_rel`] : ni `..`, ni `/` décodé, ni segment vide).
//! - **Copie** ([`run_copy`]) : parallèle, chaque fichier écrit dans `<nom>.part` par
//!   [`HttpClient::get_to`] (reprises, délais des réglages réseau) puis validé sans jamais
//!   remplacer un fichier existant ; un fichier présent (de la taille attendue si elle est connue)
//!   est sauté (reprise) ; une annulation garde les fichiers complets et supprime les `.part` ; un
//!   segment absent (4xx, échec après reprises) est noté et la copie continue. Les playlists sont
//!   écrites ensuite, puis, en dernier, l'origine `<manifeste local>.media-analyzer-origin`
//!   ([`write_origin`]) : une copie annulée n'en a pas.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use ma_hls::{MediaPlaylist, Playlist, RenditionKind, Uri, tag_attributes};
use ma_io::NetErrorKind;
use ma_net::{HttpClient, MAX_TEXT_BYTES, NetError};
use url::Url;

use super::{MAX_MEDIA_PLAYLISTS, MAX_SEGMENT_BYTES, NET_CONNECTIONS};

/// Suffixe du fichier d'origine : `<manifeste local>.media-analyzer-origin`.
pub const ORIGIN_SUFFIX: &str = ".media-analyzer-origin";

/// URI écrite à la place d'une URI refusée : un schéma qu'aucun résolveur n'ouvre (la ressource
/// est absente de la copie ; l'URI d'origine reste lisible dans `<nom>.orig`).
pub const REFUSED_URI: &str = "media-analyzer-refused:";

/// Suffixe d'un fichier en cours d'écriture.
const PART_SUFFIX: &str = ".part";
/// Suffixe de l'original d'une playlist réécrite.
const ORIG_SUFFIX: &str = ".orig";
/// Longueur maximale d'un nom de fichier local, en octets (marge pour les suffixes).
const MAX_NAME_BYTES: usize = 200;
/// Taille lue au plus d'un fichier d'origine.
const ORIGIN_MAX_BYTES: u64 = 4 << 10;

/// Balises dont l'URI désigne une ressource copiée (les autres URI de balise restent
/// distantes : clés, données de session, parties et indications LL-HLS).
const COPIED_URI_TAGS: &[&str] = &["EXT-X-MAP", "EXT-X-MEDIA", "EXT-X-I-FRAME-STREAM-INF"];

/// Une ressource à copier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyItem {
    pub url: Url,
    /// Chemin relatif sous la destination : « <hôte>/<chemin du serveur> ».
    pub rel: PathBuf,
    /// Taille attendue, si connue (playlists écrites depuis le plan).
    pub expected_len: Option<u64>,
    pub kind: CopyKind,
    /// Ressource lue par plages (`EXT-X-BYTERANGE`) : téléchargée entière, sans le plafond d'un
    /// segment ([`MAX_SEGMENT_BYTES`]).
    pub ranged: bool,
}

/// Sorte d'une ressource copiée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKind {
    Manifest,
    Init,
    Segment,
}

/// Variante d'un maître (fenêtre de choix) : rang, débit déclaré, résolution, durée (somme des
/// `EXTINF` ; 0 si sa playlist n'a pas pu être lue).
#[derive(Debug, Clone, PartialEq)]
pub struct CopyVariant {
    pub rank: u32,
    pub bandwidth: u64,
    pub resolution: Option<(u32, u32)>,
    pub duration_s: f64,
}

/// Plan d'une copie.
#[derive(Debug, Clone, PartialEq)]
pub struct CopyPlan {
    /// Ressources, chacune une fois (playlists comprises).
    pub items: Vec<CopyItem>,
    /// Playlists lues : (rel, texte à écrire, texte d'origine) ; les deux textes sont égaux
    /// quand rien n'est à réécrire (copie octet pour octet, sans `.orig`).
    pub rewrites: Vec<(PathBuf, String, String)>,
    /// Σ `BANDWIDTH` × durée / 8 des variantes (et playlists I-frame) choisies, en octets ; le
    /// débit déclaré d'une variante couvre ses rendus (RFC 8216 §4.3.4.2). 0 pour une playlist
    /// média seule (aucun débit déclaré).
    pub estimate_bytes: u64,
    /// Une playlist copiée est en direct : instantané de ce qui est listé.
    pub live: bool,
    /// `rel` du manifeste local à ouvrir (copie du maître, ou de la playlist média demandée).
    pub manifest: PathBuf,
    /// URL demandée (origine).
    pub origin: Url,
    /// Ressources écartées dès le plan : URI refusées, playlists choisies illisibles.
    pub missing: Vec<Url>,
    /// Variantes du maître, choisies ou non (une seule, rang 0, pour une playlist média).
    pub variants: Vec<CopyVariant>,
}

/// Choix de l'utilisateur.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CopyChoice {
    /// Rangs des variantes ; `None` : toutes.
    pub variants: Option<Vec<u32>>,
    /// Rendus audio (`EXT-X-MEDIA`) des groupes des variantes choisies.
    pub audio: bool,
    /// Playlists I-frame (`EXT-X-I-FRAME-STREAM-INF`).
    pub iframe: bool,
}

/// Origine d'une copie, lue à côté de son manifeste local.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyOrigin {
    pub url: Url,
    pub live: bool,
}

/// Progression d'une copie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyProgress {
    /// Fichiers traités (copiés, sautés car complets, ou notés absents).
    pub files_done: u32,
    pub files_total: u32,
    pub bytes: u64,
    pub bytes_estimate: u64,
}

/// Issue d'une copie finie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyOutcome {
    /// Manifeste local (chemin complet).
    pub manifest: PathBuf,
    /// Ressources absentes de la copie (refusées, injoignables), dans l'ordre du plan.
    pub missing: Vec<Url>,
    pub live: bool,
}

/// Échec d'une copie : réseau (annulation comprise : `Cancelled`), ou écriture locale.
#[derive(Debug)]
pub enum CopyError {
    Net(NetError),
    Io(std::io::Error),
}

impl From<NetError> for CopyError {
    fn from(e: NetError) -> CopyError {
        CopyError::Net(e)
    }
}

fn web(u: &Url) -> bool {
    matches!(u.scheme(), "http" | "https")
}

fn net_error(kind: NetErrorKind, url: &Url, detail: &str) -> NetError {
    NetError {
        kind,
        url: url.to_string(),
        detail: detail.to_string(),
    }
}

/// Décodage `%xx` d'un segment ; `None` si le résultat n'est pas de l'UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| char::from(c).to_digit(16);
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(u8::try_from(h << 4 | l).unwrap_or(0));
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Nom local d'un segment de chemin (décodé), s'il est sûr.
fn safe_name(encoded: &str) -> Option<String> {
    let d = percent_decode(encoded)?;
    let bad = d.is_empty()
        || d == "."
        || d == ".."
        || d.len() > MAX_NAME_BYTES
        || d.contains(['/', '\0']);
    (!bad).then_some(d)
}

/// Segment d'un chemin relatif : (nom local décodé, forme écrite dans une URI).
type Seg = (String, String);

/// Hôte (et port s'il est explicite) d'une URL, sans identifiants : 1er dossier de la copie.
fn host_seg(url: &Url) -> Option<Seg> {
    let host = url.host_str().filter(|h| !h.is_empty())?;
    let name = match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    };
    if name == "." || name == ".." || name.contains(['/', '\0']) {
        return None;
    }
    let written = name.replace('[', "%5B").replace(']', "%5D");
    Some((name, written))
}

/// Segments de `<hôte>/<chemin>` d'une URL `http(s)` dont chaque segment est sûr.
fn rel_segs(url: &Url) -> Option<Vec<Seg>> {
    if !web(url) {
        return None;
    }
    let mut out = vec![host_seg(url)?];
    for s in url.path_segments()? {
        out.push((safe_name(s)?, s.to_string()));
    }
    (out.len() >= 2).then_some(out)
}

/// Chemin relatif sous la destination (`<hôte>/<chemin du serveur>`, segments décodés) d'une
/// URL `http(s)` ; `None` pour tout chemin qui sortirait de la destination (« .. », « / »
/// décodé, segment vide) ou qui désignerait un fichier local (`file:`, autre schéma).
#[must_use]
pub fn safe_rel(url: &Url) -> Option<PathBuf> {
    rel_segs(url).map(|s| s.iter().map(|(n, _)| n.as_str()).collect())
}

/// Sort d'une URI d'une playlist copiée.
#[derive(Debug, PartialEq, Eq)]
enum Class {
    /// Gardée telle quelle.
    Keep,
    /// Remplacée par ce texte.
    Rewrite(String),
    /// Refusée : jamais téléchargée, remplacée par [`REFUSED_URI`].
    Refused,
}

/// Résolution locale d'une URI relative (chemin seul) depuis le dossier de la playlist rangée
/// en `stored` : segments décodés, `Err(())` si elle remonte au-dessus de la racine du serveur,
/// `Ok(None)` si elle ne se décide pas (segment illisible).
fn local_walk(stored: &[Seg], written: &str) -> Result<Option<Vec<String>>, ()> {
    let path = written.split(['?', '#']).next().unwrap_or_default();
    let mut cur: Vec<String> = stored[..stored.len() - 1]
        .iter()
        .map(|(n, _)| n.clone())
        .collect();
    for piece in path.split('/') {
        let Some(d) = percent_decode(piece) else {
            return Ok(None);
        };
        match d.as_str() {
            "." => {}
            ".." => {
                // `cur[0]` : dossier de l'hôte.
                if cur.len() <= 1 {
                    return Err(());
                }
                cur.pop();
            }
            _ => cur.push(d),
        }
    }
    Ok(Some(cur))
}

/// URI relative depuis le dossier de `stored` vers `target`.
fn relative(stored: &[Seg], target: &[Seg]) -> String {
    let from = &stored[..stored.len() - 1];
    let common = from
        .iter()
        .zip(&target[..target.len() - 1])
        .take_while(|(a, b)| a.0 == b.0)
        .count();
    let mut parts: Vec<&str> = vec![".."; from.len() - common];
    parts.extend(target[common..].iter().map(|(_, w)| w.as_str()));
    let s = parts.join("/");
    // Un 1er segment à « : » se lirait comme un schéma.
    if common == from.len() && target[common].1.contains(':') {
        format!("./{s}")
    } else {
        s
    }
}

/// Sort de l'URI `written` d'une playlist lue avec la base `base` et rangée en `stored`
/// (`remote` : URI qui reste distante). `None` : URI qui ne se résout pas (laissée telle quelle).
fn classify(written: &str, base: &Url, stored: &Url, remote: bool) -> Option<(Class, Url)> {
    let resolved = base.join(written).ok()?;
    if !web(&resolved) {
        return Some((Class::Refused, resolved));
    }
    let absolute = Url::parse(written).is_ok();
    if remote {
        let c = if absolute {
            Class::Keep
        } else {
            Class::Rewrite(resolved.to_string())
        };
        return Some((c, resolved));
    }
    let (Some(target), Some(from)) = (rel_segs(&resolved), rel_segs(stored)) else {
        return Some((Class::Refused, resolved));
    };
    let relative_path = !absolute && !written.starts_with('/');
    if relative_path {
        match local_walk(&from, written) {
            Err(()) => return Some((Class::Refused, resolved)),
            Ok(Some(walked))
                if walked.len() == target.len()
                    && walked.iter().zip(&target).all(|(a, b)| *a == b.0) =>
            {
                return Some((Class::Keep, resolved));
            }
            Ok(_) => {}
        }
    }
    Some((Class::Rewrite(relative(&from, &target)), resolved))
}

/// Playlist réécrite : seules les URI absolues ou d'un autre hôte (ou qui ne désigneraient pas
/// la même ressource une fois copiées) deviennent relatives vers `<hôte>/…` ; même nombre de
/// lignes. `None` : rien à réécrire (copie octet pour octet).
#[must_use]
pub fn rewrite_playlist(text: &str, base: &Url) -> Option<String> {
    rewrite_at(text, base, base)
}

/// Comme [`rewrite_playlist`], pour une playlist lue avec la base `base` (URL finale) et rangée
/// à l'emplacement de `stored` (URL demandée).
fn rewrite_at(text: &str, base: &Url, stored: &Url) -> Option<String> {
    let mut out = String::with_capacity(text.len() + 64);
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let eol = &line[body.len()..];
        let t = body.trim();
        if t.is_empty() {
            out.push_str(line);
            continue;
        }
        // (plage dans `body`, URI distante)
        let mut spans: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
        if let Some(tag) = t.strip_prefix('#') {
            if tag.starts_with("EXT") {
                let name = tag.split(':').next().unwrap_or_default();
                let remote = !COPIED_URI_TAGS.contains(&name);
                spans.extend(
                    tag_attributes(body)
                        .into_iter()
                        .filter(|a| a.name == "URI")
                        .map(|a| (a.value, remote)),
                );
            }
        } else {
            let start = t.as_ptr() as usize - body.as_ptr() as usize;
            spans.push((start..start + t.len(), false));
        }
        let mut new = body.to_string();
        for (range, remote) in spans.into_iter().rev() {
            let written = &body[range.clone()];
            let Some((class, _)) = classify(written, base, stored, remote) else {
                continue;
            };
            let rep = match class {
                Class::Keep => continue,
                Class::Rewrite(s) => s,
                Class::Refused => REFUSED_URI.to_string(),
            };
            new.replace_range(range, &rep);
            changed = true;
        }
        out.push_str(&new);
        out.push_str(eol);
    }
    changed.then_some(out)
}

/// Texte d'une playlist (au plus [`MAX_TEXT_BYTES`]) et son URL finale.
fn fetch_text(
    client: &HttpClient,
    url: &Url,
    cancel: &AtomicBool,
) -> Result<(Url, String), NetError> {
    let (final_url, body) = client.get_final(url, None, MAX_TEXT_BYTES, cancel)?;
    Ok((final_url, String::from_utf8_lossy(&body).into_owned()))
}

type Fetched = Result<(Url, String), NetError>;

/// Textes de `urls`, [`NET_CONNECTIONS`] requêtes au plus en même temps.
fn fetch_all(
    client: &HttpClient,
    urls: &[Url],
    cancel: &AtomicBool,
) -> Result<Vec<Fetched>, NetError> {
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<Fetched>>> = urls.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..NET_CONNECTIONS.min(urls.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= urls.len() || cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    let r = fetch_text(client, &urls[i], cancel);
                    *slots[i]
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(r);
                }
            });
        }
    });
    let mut out = Vec::with_capacity(urls.len());
    for (slot, url) in slots.into_iter().zip(urls) {
        let r = slot
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match r {
            Some(Err(e)) if e.kind == NetErrorKind::Cancelled => return Err(e),
            Some(r) => out.push(r),
            None => return Err(net_error(NetErrorKind::Cancelled, url, "")),
        }
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(net_error(NetErrorKind::Cancelled, &urls[0], ""));
    }
    Ok(out)
}

/// Plan en construction.
#[derive(Default)]
struct Builder {
    items: Vec<CopyItem>,
    index: HashMap<PathBuf, usize>,
    rewrites: Vec<(PathBuf, String, String)>,
    missing: Vec<Url>,
    live: bool,
}

impl Builder {
    fn missing(&mut self, u: Url) {
        if !self.missing.contains(&u) {
            self.missing.push(u);
        }
    }

    /// Ressource `uri` (segment, init) d'une playlist rangée en `stored`.
    fn resource(&mut self, uri: &Uri, stored: &Url, kind: CopyKind, ranged: bool) {
        let Some((class, url)) = classify(uri.as_written(), uri.base(), stored, false) else {
            return;
        };
        let rel = match (class, safe_rel(&url)) {
            (Class::Refused, _) | (_, None) => return self.missing(url),
            (_, Some(rel)) => rel,
        };
        if let Some(&i) = self.index.get(&rel) {
            self.items[i].ranged |= ranged;
            return;
        }
        self.index.insert(rel.clone(), self.items.len());
        self.items.push(CopyItem {
            url,
            rel,
            expected_len: None,
            kind,
            ranged,
        });
    }

    /// Playlist lue (`stored` : URL demandée, `base` : URL finale) ; `false` si elle est déjà
    /// au plan ou si son emplacement n'est pas sûr.
    fn playlist(&mut self, stored: &Url, base: &Url, text: String) -> bool {
        let Some(rel) = safe_rel(stored) else {
            self.missing(stored.clone());
            return false;
        };
        if self.index.contains_key(&rel) {
            return false;
        }
        let out = rewrite_at(&text, base, stored).unwrap_or_else(|| text.clone());
        self.index.insert(rel.clone(), self.items.len());
        self.items.push(CopyItem {
            url: stored.clone(),
            rel: rel.clone(),
            expected_len: Some(out.len() as u64),
            kind: CopyKind::Manifest,
            ranged: false,
        });
        self.rewrites.push((rel, out, text));
        true
    }

    /// Playlist média, ses inits et ses segments.
    fn media(&mut self, stored: &Url, base: &Url, text: String, media: &MediaPlaylist) {
        if !self.playlist(stored, base, text) {
            return;
        }
        self.live |= media.is_live();
        for seg in &media.segments {
            if let Some(map) = &seg.map {
                self.resource(&map.uri, stored, CopyKind::Init, map.byterange.is_some());
            }
            self.resource(&seg.uri, stored, CopyKind::Segment, seg.byterange.is_some());
        }
    }
}

fn duration(m: &MediaPlaylist) -> f64 {
    m.segments.iter().map(|s| s.duration).sum()
}

/// Octets estimés d'une variante : débit déclaré (bit/s) × durée.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn estimate(bandwidth: u64, duration_s: f64) -> u64 {
    let b = (bandwidth as f64 * duration_s / 8.0).ceil();
    if b.is_finite() && b > 0.0 {
        b as u64
    } else {
        0
    }
}

/// Raison d'une playlist média à lire.
enum Purpose {
    Variant(usize),
    Audio,
    IFrame(usize),
}

/// Lit le maître et les playlists choisies (lecture réseau annulable), forme le plan : chaque
/// ressource une fois (EXT-X-BYTERANGE : la ressource entière, playlist inchangée), URI de clé
/// jamais incluses. Les playlists de toutes les variantes sont lues (durées de la fenêtre de
/// choix), seules les choisies entrent au plan.
///
/// # Errors
/// Celles de la lecture de `master` (`Cancelled` si `cancel` est levé), `Refused` si `master`
/// n'est pas une URL `http(s)` sûre, `Protocol` si ce n'est pas une playlist HLS.
#[allow(clippy::too_many_lines)] // un cas par sorte de playlist
pub fn plan_hls(
    client: &HttpClient,
    master: &Url,
    choice: &CopyChoice,
    cancel: &AtomicBool,
) -> Result<CopyPlan, NetError> {
    let Some(manifest) = safe_rel(master) else {
        return Err(net_error(NetErrorKind::Refused, master, "URL hors http(s)"));
    };
    let (base, text) = fetch_text(client, master, cancel)?;
    let (pl, _) = ma_hls::parse(&text, &base)
        .map_err(|_| net_error(NetErrorKind::Protocol, master, "pas une playlist HLS"))?;
    let mut b = Builder::default();
    let mut variants = Vec::new();
    let mut estimate_bytes = 0u64;
    match pl {
        Playlist::Media(m) => {
            variants.push(CopyVariant {
                rank: 0,
                bandwidth: 0,
                resolution: None,
                duration_s: duration(&m),
            });
            b.media(master, &base, text, &m);
        }
        Playlist::Master(mp) => {
            b.playlist(master, &base, text);
            let chosen = |i: usize| {
                choice
                    .variants
                    .as_ref()
                    .is_none_or(|v| u32::try_from(i).is_ok_and(|i| v.contains(&i)))
            };
            variants = mp
                .variants
                .iter()
                .enumerate()
                .map(|(i, v)| CopyVariant {
                    rank: u32::try_from(i).unwrap_or(u32::MAX),
                    bandwidth: v.bandwidth.unwrap_or(0),
                    resolution: v.resolution,
                    duration_s: 0.0,
                })
                .collect();
            let mut jobs: Vec<(Url, Purpose)> = Vec::new();
            let mut job =
                |b: &mut Builder, uri: &Uri, purpose: Purpose, wanted: bool| match classify(
                    uri.as_written(),
                    uri.base(),
                    master,
                    false,
                ) {
                    Some((Class::Refused, u)) if wanted => b.missing(u),
                    Some((Class::Refused, _)) | None => {}
                    Some((_, u)) => jobs.push((u, purpose)),
                };
            for (i, v) in mp.variants.iter().enumerate() {
                job(&mut b, &v.uri, Purpose::Variant(i), chosen(i));
            }
            if choice.audio {
                let groups: HashSet<&str> = mp
                    .variants
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| chosen(*i))
                    .filter_map(|(_, v)| v.audio.as_deref())
                    .collect();
                for r in &mp.renditions {
                    if r.kind == RenditionKind::Audio
                        && groups.contains(r.group_id.as_str())
                        && let Some(u) = &r.uri
                    {
                        job(&mut b, u, Purpose::Audio, true);
                    }
                }
            }
            if choice.iframe {
                for (i, v) in mp.iframe_variants.iter().enumerate() {
                    job(&mut b, &v.uri, Purpose::IFrame(i), true);
                }
            }
            jobs.truncate(MAX_MEDIA_PLAYLISTS);
            let urls: Vec<Url> = jobs.iter().map(|(u, _)| u.clone()).collect();
            let fetched = if urls.is_empty() {
                Vec::new()
            } else {
                fetch_all(client, &urls, cancel)?
            };
            for ((url, purpose), r) in jobs.into_iter().zip(fetched) {
                let parsed = r.ok().and_then(|(fb, t)| match ma_hls::parse(&t, &fb) {
                    Ok((Playlist::Media(m), _)) => Some((fb, t, m)),
                    _ => None,
                });
                let wanted = match purpose {
                    Purpose::Variant(i) => {
                        let d = parsed.as_ref().map_or(0.0, |(_, _, m)| duration(m));
                        variants[i].duration_s = d;
                        if chosen(i) {
                            estimate_bytes =
                                estimate_bytes.saturating_add(estimate(variants[i].bandwidth, d));
                        }
                        chosen(i)
                    }
                    Purpose::IFrame(i) => {
                        let d = parsed.as_ref().map_or(0.0, |(_, _, m)| duration(m));
                        let bw = mp.iframe_variants[i].bandwidth.unwrap_or(0);
                        estimate_bytes = estimate_bytes.saturating_add(estimate(bw, d));
                        true
                    }
                    Purpose::Audio => true,
                };
                if !wanted {
                    continue;
                }
                match parsed {
                    Some((fb, t, m)) => b.media(&url, &fb, t, &m),
                    None => b.missing(url),
                }
            }
        }
    }
    Ok(CopyPlan {
        items: b.items,
        rewrites: b.rewrites,
        estimate_bytes,
        live: b.live,
        manifest,
        origin: master.clone(),
        missing: b.missing,
        variants,
    })
}

/// `path` suivi de `suffix`.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Écrit `bytes` dans `path` (remplacé s'il existe) par un fichier `.part` renommé.
fn write_replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let part = with_suffix(path, PART_SUFFIX);
    let r = std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, path));
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r
}

/// Donne à `part` son nom `path` sans jamais remplacer un fichier : lien dur exclusif puis
/// suppression de `part` ; un fichier apparu entre-temps est gardé (copie déjà complète).
fn commit(part: &Path, path: &Path) -> std::io::Result<()> {
    match std::fs::hard_link(part, path) {
        Ok(()) => std::fs::remove_file(part),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => std::fs::remove_file(part),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::Unsupported | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            if std::fs::symlink_metadata(path).is_ok() {
                std::fs::remove_file(part)
            } else {
                std::fs::rename(part, path)
            }
        }
        Err(e) => {
            let _ = std::fs::remove_file(part);
            Err(e)
        }
    }
}

fn disk_full(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
    )
}

/// Issue d'un fichier.
enum Fetch {
    Done,
    Missing,
    Cancelled,
    Fatal(CopyError),
}

/// Compteurs partagés d'une copie.
struct Shared<'a> {
    plan: &'a CopyPlan,
    done: AtomicU32,
    total: u32,
    bytes: AtomicU64,
    progress: &'a (dyn Fn(CopyProgress) + Sync),
}

impl Shared<'_> {
    fn report(&self) {
        (self.progress)(CopyProgress {
            files_done: self.done.load(Ordering::SeqCst),
            files_total: self.total,
            bytes: self.bytes.load(Ordering::SeqCst),
            bytes_estimate: self.plan.estimate_bytes,
        });
    }
}

fn fetch_item(
    client: &HttpClient,
    item: &CopyItem,
    dest: &Path,
    cancel: &AtomicBool,
    sh: &Shared<'_>,
) -> Fetch {
    let path = dest.join(&item.rel);
    if let Ok(md) = std::fs::symlink_metadata(&path)
        && md.is_file()
        && item.expected_len.is_none_or(|n| n == md.len())
    {
        sh.bytes.fetch_add(md.len(), Ordering::SeqCst);
        return Fetch::Done;
    }
    let local = |e: std::io::Error| {
        if disk_full(&e) {
            Fetch::Fatal(CopyError::Io(e))
        } else {
            // Emplacement inutilisable (un fichier tient lieu de dossier…) : ressource absente.
            Fetch::Missing
        }
    };
    if let Some(parent) = path.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return local(e);
    }
    let part = with_suffix(&path, PART_SUFFIX);
    let mut file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&part)
    {
        Ok(f) => f,
        Err(e) => return local(e),
    };
    let cap = item.expected_len.unwrap_or(match item.kind {
        CopyKind::Manifest => MAX_TEXT_BYTES,
        _ if item.ranged => u64::MAX,
        _ => MAX_SEGMENT_BYTES,
    });
    let mut last = 0u64;
    let got = client.get_to(&item.url, &mut file, cap, cancel, &mut |received, _| {
        if received >= last {
            sh.bytes.fetch_add(received - last, Ordering::SeqCst);
        } else {
            // Reprise depuis le début : les octets déjà comptés sont réécrits.
            sh.bytes.fetch_sub(last - received, Ordering::SeqCst);
        }
        last = received;
        sh.report();
    });
    drop(file);
    match got {
        Ok(_) => match commit(&part, &path) {
            Ok(()) => Fetch::Done,
            Err(e) => {
                sh.bytes.fetch_sub(last, Ordering::SeqCst);
                local(e)
            }
        },
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            sh.bytes.fetch_sub(last, Ordering::SeqCst);
            if cancel.load(Ordering::SeqCst) || e.kind == NetErrorKind::Cancelled {
                Fetch::Cancelled
            } else if e.kind == NetErrorKind::TooLarge && last < cap {
                // Écriture impossible avant le plafond : le disque est plein.
                Fetch::Fatal(CopyError::Net(e))
            } else {
                Fetch::Missing
            }
        }
    }
}

/// Exécute le plan sous `dest` : parallèle (au plus `connections`), reprise (fichier présent de
/// taille attendue sauté), annulation qui garde les fichiers complets ; écrit en dernier
/// `<dest>/<manifest>.media-analyzer-origin` ; rend les absents.
///
/// # Errors
/// `CopyError::Net` de genre `Cancelled` si `cancel` est levé (fichiers complets gardés, aucun
/// `.part`, pas de fichier d'origine), `TooLarge` si le disque est plein ; `CopyError::Io` si
/// une playlist ou l'origine ne peut être écrite.
pub fn run_copy(
    client: &HttpClient,
    plan: &CopyPlan,
    dest: &Path,
    connections: usize,
    cancel: &AtomicBool,
    progress: &(dyn Fn(CopyProgress) + Sync),
) -> Result<CopyOutcome, CopyError> {
    let written: HashSet<&Path> = plan.rewrites.iter().map(|(r, _, _)| r.as_path()).collect();
    let fetch: Vec<(usize, &CopyItem)> = plan
        .items
        .iter()
        .enumerate()
        .filter(|(_, i)| !(i.kind == CopyKind::Manifest && written.contains(i.rel.as_path())))
        .collect();
    let sh = Shared {
        plan,
        done: AtomicU32::new(0),
        total: u32::try_from(plan.items.len()).unwrap_or(u32::MAX),
        bytes: AtomicU64::new(0),
        progress,
    };
    let next = AtomicUsize::new(0);
    let missing: Mutex<Vec<usize>> = Mutex::new(Vec::new());
    let fatal: Mutex<Option<CopyError>> = Mutex::new(None);
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        for _ in 0..connections.max(1).min(fetch.len()) {
            s.spawn(|| {
                loop {
                    if cancel.load(Ordering::SeqCst) || stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let k = next.fetch_add(1, Ordering::SeqCst);
                    let Some(&(i, item)) = fetch.get(k) else {
                        break;
                    };
                    match fetch_item(client, item, dest, cancel, &sh) {
                        Fetch::Done => {}
                        Fetch::Missing => missing
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .push(i),
                        Fetch::Cancelled => break,
                        Fetch::Fatal(e) => {
                            stop.store(true, Ordering::SeqCst);
                            fatal
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .get_or_insert(e);
                            break;
                        }
                    }
                    sh.done.fetch_add(1, Ordering::SeqCst);
                    sh.report();
                }
            });
        }
    });
    if cancel.load(Ordering::SeqCst) {
        return Err(CopyError::Net(net_error(
            NetErrorKind::Cancelled,
            &plan.origin,
            "",
        )));
    }
    if let Some(e) = fatal
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
    {
        return Err(e);
    }
    for (rel, text, orig) in &plan.rewrites {
        let path = dest.join(rel);
        write_replace(&path, text.as_bytes()).map_err(CopyError::Io)?;
        if text != orig {
            write_replace(&with_suffix(&path, ORIG_SUFFIX), orig.as_bytes())
                .map_err(CopyError::Io)?;
        }
        sh.done.fetch_add(1, Ordering::SeqCst);
        sh.report();
    }
    let manifest = dest.join(&plan.manifest);
    write_origin(
        &manifest,
        &CopyOrigin {
            url: plan.origin.clone(),
            live: plan.live,
        },
    )
    .map_err(CopyError::Io)?;
    let mut idx = missing
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    idx.sort_unstable();
    let mut out = plan.missing.clone();
    out.extend(idx.into_iter().map(|i| plan.items[i].url.clone()));
    Ok(CopyOutcome {
        manifest,
        missing: out,
        live: plan.live,
    })
}

/// Écrit l'origine (UTF-8, deux lignes : URL, puis `live` ou `vod`) à côté de `manifest`.
///
/// # Errors
/// Celles de l'écriture.
pub fn write_origin(manifest: &Path, origin: &CopyOrigin) -> std::io::Result<()> {
    let kind = if origin.live { "live" } else { "vod" };
    write_replace(
        &with_suffix(manifest, ORIGIN_SUFFIX),
        format!("{}\n{kind}\n", origin.url).as_bytes(),
    )
}

/// Origine de la copie dont `manifest` est le manifeste local : lecture bornée à 4 Kio ;
/// `None` si absente, illisible, ou si l'URL n'est pas `http(s)`.
#[must_use]
pub fn read_origin(manifest: &Path) -> Option<CopyOrigin> {
    let mut bytes = Vec::new();
    File::open(with_suffix(manifest, ORIGIN_SUFFIX))
        .ok()?
        .take(ORIGIN_MAX_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let mut lines = text.lines();
    let url = Url::parse(lines.next()?.trim()).ok().filter(web)?;
    let live = match lines.next()?.trim() {
        "live" => true,
        "vod" => false,
        _ => return None,
    };
    Some(CopyOrigin { url, live })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn classify_relative_and_absolute() {
        let pl = u("http://h.test/a/b/index.m3u8");
        let c = |w: &str| classify(w, &pl, &pl, false).unwrap().0;
        assert_eq!(c("seg.ts"), Class::Keep);
        assert_eq!(c("../c/seg.ts"), Class::Keep);
        assert_eq!(c("./seg.ts?tok=1"), Class::Keep);
        assert_eq!(
            c("http://h.test/a/b/seg.ts"),
            Class::Rewrite("seg.ts".into())
        );
        assert_eq!(c("/x/seg.ts"), Class::Rewrite("../../x/seg.ts".into()));
        assert_eq!(
            c("//o.test:81/seg.ts"),
            Class::Rewrite("../../../o.test:81/seg.ts".into())
        );
        assert_eq!(c("../../../x.ts"), Class::Refused);
        assert_eq!(c("file:///etc/passwd"), Class::Refused);
        assert_eq!(
            c("http://h.test/a/b/a:b.ts"),
            Class::Rewrite("./a:b.ts".into())
        );
        // URI distante : rendue absolue.
        assert_eq!(
            classify("../k.bin", &pl, &pl, true).unwrap().0,
            Class::Rewrite("http://h.test/a/k.bin".into())
        );
    }

    #[test]
    fn origin_round_trip_and_bounds() {
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join("master.m3u8");
        assert_eq!(read_origin(&m), None);
        let o = CopyOrigin {
            url: u("http://user:pw@h.test/master.m3u8"),
            live: true,
        };
        write_origin(&m, &o).unwrap();
        assert_eq!(read_origin(&m), Some(o));
        std::fs::write(with_suffix(&m, ORIGIN_SUFFIX), "file:///etc/passwd\nvod\n").unwrap();
        assert_eq!(read_origin(&m), None);
    }
}
