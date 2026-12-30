//! Reconstitution des segments non listés d'une variante (décision 12, spec §3.3 bis).
//!
//! - **Motif** ([`infer_pattern`], `HLS.RECON.01`) : `préfixe + numéro + suffixe`, avec
//!   `numéro = séquence + décalage` constant, vérifié sur **tous** les segments listés (au moins
//!   deux), tous dans le même dossier de la même origine. Le motif porte sur le dernier élément
//!   du chemin de l'URI résolue et sa requête (`chunk-12.ts?x=1`), sous sa forme encodée.
//! - **Découverte** ([`reconstruct`]) : par listage quand c'est possible (dossier local par
//!   `read_dir`, page d'index HTTP plafonnée à `MAX_TEXT_BYTES`, `HLS.RECON.02`), sinon par
//!   sondage (`HEAD`, repli `GET` d'un octet, [`NET_CONNECTIONS`] requêtes en parallèle,
//!   `HLS.RECON.03`). On descend depuis le 1er segment listé et on monte depuis le dernier ;
//!   [`RECONSTRUCT_STOP_AFTER`] absences de suite arrêtent, les absences isolées entre deux
//!   présents deviennent des lignes reconstituées (absentes au dimensionnement), et
//!   [`RECONSTRUCT_MAX`] numéros au plus sont examinés par sens.
//! - **Origine** (décision 11) : les URI reconstituées gardent l'origine et le dossier des
//!   segments listés, et passent par le même résolveur : un manifeste distant ne désigne jamais
//!   de fichier, et le dossier n'est listé par `read_dir` que pour un manifeste local.
//! - **Propriétés** (`HLS.RECON.05`) : ni durée déclarée, ni discontinuité, ni plage, ni
//!   balise ; la clé du 1er segment listé si tous les segments listés ont la même, sinon aucune
//!   (`hls-reconstruct-key-unknown`).
//! - **Quand** : jamais à l'ouverture du manifeste. [`reconstruct_variant`] est la 1re phase du
//!   contrôle de fond (moteur) ; son résultat va à [`crate::VariantInput::reconstructed`].
//! - **Annulation** : le jeton est observé par tranches de 50 ms ; les sondages en cours ne
//!   sont pas attendus. Borne des fils détachés : au plus 4 fils de sondage ([`NET_CONNECTIONS`])
//!   et 1 fil de listage par appel, chacun se termine après sa requête en cours, dans les délais
//!   de connexion et de lecture du client, en 50 ms au plus quand le jeton passé est celui de la
//!   session (que le résolveur garde aussi).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ma_core::{Message, Param, Severity};
use ma_hls::MediaSegment;
use ma_io::{IoError, NetErrorKind};
use url::Url;

use super::hls::{VARIANT_SUB_FAMILY, plan_of, playlist_of};
use super::listing;
use super::table::{SegmentOrigin, SegmentPlan};
use super::{
    MAX_MANIFEST_SEGMENTS, MAX_SEGMENTS, NET_CONNECTIONS, OttFormat, OttManifest, VariantRef,
    shown_url,
};
use crate::messages::{
    HLS_RECONSTRUCT_BYTERANGE, HLS_RECONSTRUCT_KEY_UNKNOWN, HLS_RECONSTRUCT_NO_PATTERN,
    HLS_RECONSTRUCTED,
};
use crate::registry::{Location, Resolver};

/// Absences de suite qui arrêtent la découverte dans un sens.
pub const RECONSTRUCT_STOP_AFTER: u32 = 3;
/// Numéros examinés au plus par sens.
pub const RECONSTRUCT_MAX: u32 = 10_000;

/// Chiffres d'un numéro au plus (`u64::MAX` en a 20 : 19 tiennent toujours).
const MAX_DIGITS: usize = 19;
/// Tranche d'attente des sondages (observation du jeton).
const SLICE: Duration = Duration::from_millis(50);

/// Motif de nommage des segments d'une variante : `prefix`, numéro, `suffix`, où
/// `numéro = seq × step + offset`. `width` : largeur du numéro complété de zéros (0 : sans zéros).
/// HLS : dernier élément du chemin et requête ; DASH ([`super::template_pattern`]) : URL entière.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UriPattern {
    pub prefix: String,
    pub width: usize,
    pub suffix: String,
    pub offset: i64,
    /// Pas entre deux numéros : 1, ou la durée d'un segment (`$Time$` d'un MPD).
    pub step: u64,
}

impl UriPattern {
    /// Numéro du segment de séquence `seq` (`None` : hors des entiers).
    #[must_use]
    pub fn number(&self, seq: u64) -> Option<u64> {
        let n = i128::from(seq).checked_mul(i128::from(self.step))?;
        u64::try_from(n.checked_add(i128::from(self.offset))?).ok()
    }

    /// Séquence du segment de numéro `number` (`None` : hors des entiers).
    #[must_use]
    pub fn seq(&self, number: u64) -> Option<u64> {
        let n = i128::from(number) - i128::from(self.offset);
        (self.on_step(number)).then(|| u64::try_from(n / i128::from(self.step)).ok())?
    }

    /// `number` est à un nombre entier de pas de `offset`.
    fn on_step(&self, number: u64) -> bool {
        let n = i128::from(number) - i128::from(self.offset);
        n.checked_rem(i128::from(self.step)) == Some(0)
    }

    /// Nom (dernier élément du chemin et requête) du segment de numéro `number`. La largeur est
    /// bornée à 19 chiffres (un motif construit par l'appelant n'alloue jamais plus).
    #[must_use]
    pub fn name(&self, number: u64) -> String {
        format!(
            "{}{:0w$}{}",
            self.prefix,
            number,
            self.suffix,
            w = self.width.min(MAX_DIGITS)
        )
    }

    /// Motif utilisable : largeur d'au plus 19 chiffres (celle d'un `u64` écrit), pas non nul.
    fn is_valid(&self) -> bool {
        self.width <= MAX_DIGITS && self.step > 0
    }

    /// Numéro d'un nom qui suit le motif.
    #[must_use]
    pub fn parse(&self, name: &str) -> Option<u64> {
        let digits = name
            .strip_prefix(self.prefix.as_str())?
            .strip_suffix(self.suffix.as_str())?;
        parse_digits(digits, self.width).filter(|&n| self.on_step(n))
    }

    /// Numéro d'un élément de chemin `segment` (et de sa requête `query`) qui suit le motif.
    /// Un motif dont le numéro est dans le chemin ignore la requête du lien (une page d'index
    /// n'en met pas) ; un numéro dans la requête la demande.
    pub(crate) fn parse_leaf(&self, segment: &str, query: Option<&str>) -> Option<u64> {
        if self.prefix.contains('?') {
            return self.parse(&format!("{segment}?{}", query?));
        }
        let suffix = self.suffix.split('?').next().unwrap_or_default();
        let digits = segment
            .strip_prefix(self.prefix.as_str())?
            .strip_suffix(suffix)?;
        parse_digits(digits, self.width).filter(|&n| self.on_step(n))
    }
}

/// Numéro écrit en chiffres décimaux : largeur `width` complétée de zéros (un numéro plus long
/// n'a pas de zéro en tête), ou sans zéro en tête (`width` 0).
fn parse_digits(d: &str, width: usize) -> Option<u64> {
    if d.is_empty() || d.len() > MAX_DIGITS || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let leading_zero = d.len() > 1 && d.starts_with('0');
    let ok = if width == 0 {
        !leading_zero
    } else {
        d.len() == width || (d.len() > width && !leading_zero)
    };
    if ok { d.parse().ok() } else { None }
}

/// Origine et dossier (chemin jusqu'au dernier `/` compris) d'une URL, et son nom (dernier
/// élément du chemin, puis `?` et la requête s'il y en a une).
fn split(url: &Url) -> Option<(String, String, String)> {
    let (dir, last) = url.path().rsplit_once('/')?;
    if last.is_empty() {
        return None;
    }
    let name = match url.query() {
        Some(q) => format!("{last}?{q}"),
        None => last.to_string(),
    };
    Some((url.origin().ascii_serialization(), format!("{dir}/"), name))
}

/// Plages d'octets des suites de chiffres de `s`.
fn digit_runs(s: &str) -> Vec<(usize, usize)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            out.push((start, i));
        } else {
            i += 1;
        }
    }
    out
}

/// Motif commun aux URI `segments` (au moins deux, résolues dans le même dossier de la même
/// origine), vérifié sur **tous** (voir le module) ; `None` sinon (noms horodatés, empreintes,
/// décalage non constant). La suite de chiffres retenue est la dernière qui convient.
#[must_use]
pub fn infer_pattern(segments: &[MediaSegment]) -> Option<UriPattern> {
    let entries: Vec<(u64, Url)> = segments
        .iter()
        .map(|s| super::cited(&s.uri).ok().map(|u| (s.seq, u)))
        .collect::<Option<_>>()?;
    infer_from(&entries)
}

/// [`infer_pattern`] sur des couples (séquence, URI résolue).
pub(crate) fn infer_from(entries: &[(u64, Url)]) -> Option<UriPattern> {
    if entries.len() < 2 {
        return None;
    }
    let mut names = Vec::with_capacity(entries.len());
    let mut place: Option<(String, String)> = None;
    for (seq, url) in entries {
        let (origin, dir, name) = split(url)?;
        match &place {
            Some(p) if *p != (origin.clone(), dir.clone()) => return None,
            Some(_) => {}
            None => place = Some((origin, dir)),
        }
        names.push((*seq, name));
    }
    let first = &names[0].1;
    digit_runs(first)
        .into_iter()
        .rev()
        .find_map(|(a, b)| check_run(&names, &first[..a], &first[b..]))
}

/// Motif de préfixe `prefix` et de suffixe `suffix` s'il convient à tous les `names`.
fn check_run(names: &[(u64, String)], prefix: &str, suffix: &str) -> Option<UriPattern> {
    let mut offset: Option<i64> = None;
    let mut padded: Option<usize> = None;
    let mut digits = Vec::with_capacity(names.len());
    for (seq, name) in names {
        let d = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
        if d.is_empty() || d.len() > MAX_DIGITS || !d.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n: u64 = d.parse().ok()?;
        let o = i64::try_from(i128::from(n) - i128::from(*seq)).ok()?;
        if *offset.get_or_insert(o) != o {
            return None;
        }
        if d.len() > 1 && d.starts_with('0') {
            // Zéros en tête : largeur fixe, la même pour tous.
            if *padded.get_or_insert(d.len()) != d.len() {
                return None;
            }
        }
        digits.push(d);
    }
    let width = padded.unwrap_or(0);
    if !digits.iter().all(|d| parse_digits(d, width).is_some()) {
        return None;
    }
    Some(UriPattern {
        prefix: prefix.to_string(),
        width,
        suffix: suffix.to_string(),
        offset: offset?,
        step: 1,
    })
}

/// Mode de découverte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discovery {
    /// Dossier local ou page d'index HTTP.
    Listing,
    /// Sondage (`HEAD`).
    Probe,
}

/// Segments reconstitués d'une variante, dans l'ordre des séquences : `before` précède le 1er
/// segment listé, `after` suit le dernier.
#[derive(Debug, Clone, PartialEq)]
pub struct Reconstructed {
    pub before: Vec<SegmentPlan>,
    pub after: Vec<SegmentPlan>,
    pub via: Discovery,
}

impl Reconstructed {
    /// Segments reconstitués (lignes absentes comprises).
    #[must_use]
    pub fn len(&self) -> usize {
        self.before.len() + self.after.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn cancelled(url: &Url) -> IoError {
    IoError::Net {
        kind: NetErrorKind::Cancelled,
        url: shown_url(url),
    }
}

/// Reconstitue les segments non listés autour de `listed` (segments listés d'une variante, dans
/// l'ordre) selon `pattern` (voir le module). Une liste vide ou en `EXT-X-BYTERANGE` ne donne
/// rien.
///
/// # Errors
/// `IoError::Net { kind: Cancelled }` si `cancel` est levé (rendu en moins de 50 ms, sans
/// attendre les sondages en cours).
pub fn reconstruct(
    listed: &[SegmentPlan],
    pattern: &UriPattern,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
) -> Result<Reconstructed, IoError> {
    reconstruct_within(listed, pattern, resolver, cancel, u64::MAX)
}

/// [`reconstruct`], au plus `budget` segments reconstitués en tout.
pub(crate) fn reconstruct_within(
    listed: &[SegmentPlan],
    pattern: &UriPattern,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
    budget: u64,
) -> Result<Reconstructed, IoError> {
    let empty = |via| Reconstructed {
        before: Vec::new(),
        after: Vec::new(),
        via,
    };
    let (Some(first), Some(last)) = (listed.first(), listed.last()) else {
        return Ok(empty(Discovery::Probe));
    };
    if listed.iter().any(|p| p.byterange.is_some()) || !pattern.is_valid() {
        return Ok(empty(Discovery::Probe));
    }
    let (Some(first_n), Some(last_n)) = (pattern.number(first.seq), pattern.number(last.seq))
    else {
        return Ok(empty(Discovery::Probe));
    };
    let base = &first.uri;
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(base));
    }
    let maker = Maker::new(listed, pattern);
    let max = u64::from(RECONSTRUCT_MAX);
    let reach = max.saturating_mul(pattern.step);
    let away = |k: u64| k.checked_mul(pattern.step);
    let down: Vec<u64> = (1..=max)
        .map_while(|k| first_n.checked_sub(away(k)?))
        .take_while(|&n| pattern.seq(n).is_some())
        .collect();
    let up: Vec<u64> = (1..=max)
        .map_while(|k| last_n.checked_add(away(k)?))
        .take_while(|&n| pattern.seq(n).is_some())
        .collect();
    let listed_numbers: HashSet<u64> = listed
        .iter()
        .filter_map(|p| pattern.number(p.seq))
        .collect();
    let window =
        |n: u64| (n < first_n && first_n - n <= reach) || (n > last_n && n - last_n <= reach);
    let found = listing::list(base, pattern, resolver, cancel, &listed_numbers, window)?;
    let (before, after, via) = if let Some(present) = found {
        let mut oracle = |batch: &[u64]| Ok(batch.iter().map(|n| present.contains(n)).collect());
        let before = walk(&down, budget, &mut oracle)?;
        let rest = budget.saturating_sub(before.len() as u64);
        let after = walk(&up, rest, &mut oracle)?;
        (before, after, Discovery::Listing)
    } else {
        let mut prober = Prober::new(resolver, cancel, base);
        let mut oracle = |batch: &[u64]| {
            let urls: Vec<Option<Url>> = batch.iter().map(|&n| maker.url(n)).collect();
            prober.probe(&urls)
        };
        let before = walk(&down, budget, &mut oracle)?;
        let rest = budget.saturating_sub(before.len() as u64);
        let after = walk(&up, rest, &mut oracle)?;
        (before, after, Discovery::Probe)
    };
    let mut before: Vec<SegmentPlan> = before.into_iter().filter_map(|n| maker.plan(n)).collect();
    before.reverse();
    let after = after.into_iter().filter_map(|n| maker.plan(n)).collect();
    Ok(Reconstructed { before, after, via })
}

/// Présence d'un lot de numéros.
pub(super) type Oracle<'o> = dyn FnMut(&[u64]) -> Result<Vec<bool>, IoError> + 'o;

/// Numéros retenus en parcourant `candidates` dans l'ordre (en s'éloignant de la fenêtre) :
/// chaque présent, et les absents isolés qui le précèdent ; [`RECONSTRUCT_STOP_AFTER`] absences
/// de suite, ou `budget` numéros retenus, arrêtent. `oracle` dit la présence d'un lot de
/// numéros consécutifs ([`NET_CONNECTIONS`] à la fois).
pub(super) fn walk(
    candidates: &[u64],
    budget: u64,
    oracle: &mut Oracle<'_>,
) -> Result<Vec<u64>, IoError> {
    let mut kept = Vec::new();
    let mut gap: Vec<u64> = Vec::new();
    for batch in candidates.chunks(NET_CONNECTIONS) {
        let present = oracle(batch)?;
        for (&n, &here) in batch.iter().zip(&present) {
            if here {
                if (kept.len() + gap.len()) as u64 + 1 > budget {
                    return Ok(kept);
                }
                kept.append(&mut gap);
                kept.push(n);
            } else {
                gap.push(n);
                if gap.len() >= RECONSTRUCT_STOP_AFTER as usize {
                    return Ok(kept);
                }
            }
        }
    }
    Ok(kept)
}

/// Fabrique des URI et des lignes reconstituées.
struct Maker {
    template: Url,
    dir: String,
    pattern: UriPattern,
    key: Option<Arc<super::KeyInfo>>,
}

impl Maker {
    fn new(listed: &[SegmentPlan], pattern: &UriPattern) -> Maker {
        let template = listed[0].uri.clone();
        let dir = template
            .path()
            .rsplit_once('/')
            .map_or_else(|| "/".to_string(), |(d, _)| format!("{d}/"));
        let key = listed[0].key.clone();
        let key = listed
            .iter()
            .all(|p| p.key.as_deref() == key.as_deref())
            .then_some(key)
            .flatten();
        Maker {
            template,
            dir,
            pattern: pattern.clone(),
            key,
        }
    }

    /// URI du numéro `n` : même origine et même dossier que le 1er segment listé.
    fn url(&self, n: u64) -> Option<Url> {
        let name = self.pattern.name(n);
        let (path, query) = match name.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (name.as_str(), None),
        };
        if path.is_empty() || path.contains('/') {
            return None;
        }
        let mut u = self.template.clone();
        u.set_path(&format!("{}{path}", self.dir));
        u.set_query(query);
        u.set_fragment(None);
        // Garde-fou : l'URI reste dans le dossier listé.
        let (_, dir, _) = split(&u)?;
        (dir == self.dir).then_some(u)
    }

    fn plan(&self, n: u64) -> Option<SegmentPlan> {
        Some(SegmentPlan {
            seq: self.pattern.seq(n)?,
            uri: self.url(n)?,
            origin: SegmentOrigin::Reconstructed,
            declared_start: None,
            declared_duration: None,
            byterange: None,
            discontinuity: false,
            gap: false,
            key: self.key.clone(),
            init: None,
            dash: None,
        })
    }
}

/// Sondage en parallèle sur [`NET_CONNECTIONS`] fils détachés (voir le module).
pub(super) struct Prober<'c> {
    jobs: Option<mpsc::Sender<(usize, Url)>>,
    results: mpsc::Receiver<(usize, Result<bool, IoError>)>,
    cancel: &'c AtomicBool,
    base: Url,
    /// Arrêt des fils (levé à la fin de la découverte ou à l'annulation).
    stop: Arc<AtomicBool>,
}

impl<'c> Prober<'c> {
    pub(super) fn new(
        resolver: &Arc<dyn Resolver>,
        cancel: &'c AtomicBool,
        base: &Url,
    ) -> Prober<'c> {
        let (job_tx, job_rx) = mpsc::channel::<(usize, Url)>();
        let (res_tx, res_rx) = mpsc::channel();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let stop = Arc::new(AtomicBool::new(false));
        for _ in 0..NET_CONNECTIONS {
            let job_rx = Arc::clone(&job_rx);
            let res_tx = res_tx.clone();
            let resolver = Arc::clone(resolver);
            let stop = Arc::clone(&stop);
            // Fil refusé par le système : les autres prennent la file (aucun : annulation par
            // le jeton, la file n'avance plus).
            drop(
                std::thread::Builder::new()
                    .name("ma-hls-probe".into())
                    .spawn(move || {
                        loop {
                            let job = job_rx.lock().unwrap_or_else(PoisonError::into_inner).recv();
                            let Ok((i, url)) = job else { break };
                            if stop.load(Ordering::SeqCst) {
                                break;
                            }
                            // Un résolveur qui panique rend un échec (absence) : le lot n'attend
                            // jamais un résultat qui ne viendra pas.
                            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                resolver.exists(&Location::Url(url))
                            }))
                            .unwrap_or(Err(IoError::InvalidData("ott-probe-panic")));
                            if res_tx.send((i, r)).is_err() {
                                break;
                            }
                        }
                    }),
            );
        }
        Prober {
            jobs: Some(job_tx),
            results: res_rx,
            cancel,
            base: base.clone(),
            stop,
        }
    }

    /// Présence de chaque URI de `urls` (`None` : numéro sans URI, absent). Un échec autre que
    /// l'annulation vaut absence.
    pub(super) fn probe(&mut self, urls: &[Option<Url>]) -> Result<Vec<bool>, IoError> {
        let mut out = vec![false; urls.len()];
        let mut waiting = 0usize;
        if let Some(jobs) = &self.jobs {
            for (i, u) in urls.iter().enumerate() {
                if let Some(u) = u
                    && jobs.send((i, u.clone())).is_ok()
                {
                    waiting += 1;
                }
            }
        }
        let mut seen: HashMap<usize, bool> = HashMap::new();
        while seen.len() < waiting {
            if self.cancel.load(Ordering::SeqCst) {
                return Err(cancelled(&self.base));
            }
            match self.results.recv_timeout(SLICE) {
                Ok((i, r)) => match r {
                    Ok(here) => {
                        seen.insert(i, here);
                    }
                    Err(IoError::Net {
                        kind: NetErrorKind::Cancelled,
                        ..
                    }) => return Err(cancelled(&self.base)),
                    Err(_) => {
                        seen.insert(i, false);
                    }
                },
                Err(RecvTimeoutError::Timeout) => {}
                // Plus aucun fil (refusés par le système) : les numéros restants valent absents.
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        for (i, here) in seen {
            if let Some(o) = out.get_mut(i) {
                *o = here;
            }
        }
        Ok(out)
    }
}

impl Drop for Prober<'_> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.jobs = None;
    }
}

/// Message de la reconstitution d'une variante ou d'un rendu, de la famille du manifeste (R6).
fn variant_message(
    format: OttFormat,
    def: &'static ma_core::MsgDef,
    severity: Severity,
    which: VariantRef,
) -> Message {
    let m = Message::new(def, severity, format.family(), VARIANT_SUB_FAMILY);
    match which {
        VariantRef::Variant(n) => m
            .param("variant", Param::UInt(u64::from(n)))
            .param("playlist", Param::Text(format!("variant:{n}"))),
        VariantRef::Rendition(n) => m.param("playlist", Param::Text(format!("rendition:{n}"))),
    }
}

/// Segments listés de toutes les playlists médias du manifeste (une playlist partagée compte
/// une fois).
fn listed_total(m: &OttManifest) -> u64 {
    let mut seen = HashSet::new();
    m.variant_playlists
        .iter()
        .chain(&m.rendition_playlists)
        .flatten()
        .filter(|p| seen.insert(Arc::as_ptr(p) as usize))
        .map(|p| p.segments.len() as u64)
        .sum()
}

/// 1re phase du contrôle de fond pour la variante ou le rendu `which` (voir le module) :
/// segments reconstitués, et messages (`hls-reconstructed`, `hls-reconstruct-no-pattern`,
/// `hls-reconstruct-byterange`, `hls-reconstruct-key-unknown`). `already` : segments déjà
/// reconstitués pour les autres variantes du manifeste ; avec les segments listés, ils
/// comptent dans le budget du manifeste (`MAX_MANIFEST_SEGMENTS`), et une variante ne dépasse
/// jamais [`MAX_SEGMENTS`]. `None` : rien à reconstituer (variante injoignable, sans motif, en
/// `EXT-X-BYTERANGE`, budget épuisé).
///
/// # Errors
/// `IoError::Net { kind: Cancelled }` si `cancel` est levé.
pub fn reconstruct_variant(
    manifest: &OttManifest,
    which: VariantRef,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
    already: u64,
) -> Result<(Option<Arc<Reconstructed>>, Vec<Message>), IoError> {
    // Une copie est figée : ses segments non listés ne se cherchent ni sur le disque, ni en ligne.
    if resolver.local_copy().is_some() {
        return Ok((None, Vec::new()));
    }
    let Ok((playlist, _)) = playlist_of(manifest, which) else {
        return Ok((None, Vec::new()));
    };
    if playlist.segments.iter().any(|s| s.byterange.is_some()) {
        let m = variant_message(
            manifest.format,
            &HLS_RECONSTRUCT_BYTERANGE,
            Severity::Info,
            which,
        );
        return Ok((None, vec![m]));
    }
    let Some(pattern) = infer_pattern(&playlist.segments) else {
        let m = variant_message(
            manifest.format,
            &HLS_RECONSTRUCT_NO_PATTERN,
            Severity::Info,
            which,
        );
        return Ok((None, vec![m]));
    };
    let listed = plan_of(&playlist);
    let budget = MAX_MANIFEST_SEGMENTS
        .saturating_sub(listed_total(manifest))
        .saturating_sub(already)
        .min(u64::from(MAX_SEGMENTS).saturating_sub(listed.len() as u64));
    let r = reconstruct_within(&listed, &pattern, resolver, cancel, budget)?;
    let mut msgs = vec![
        variant_message(manifest.format, &HLS_RECONSTRUCTED, Severity::Info, which)
            .param("before", Param::UInt(r.before.len() as u64))
            .param("after", Param::UInt(r.after.len() as u64))
            .param(
                "mode",
                Param::Text(
                    match r.via {
                        Discovery::Listing => "listing",
                        Discovery::Probe => "probe",
                    }
                    .to_string(),
                ),
            ),
    ];
    let first_key = listed.first().and_then(|p| p.key.clone());
    if !r.is_empty()
        && listed
            .iter()
            .any(|p| p.key.as_deref() != first_key.as_deref())
    {
        msgs.push(variant_message(
            manifest.format,
            &HLS_RECONSTRUCT_KEY_UNKNOWN,
            Severity::Warning,
            which,
        ));
    }
    Ok((Some(Arc::new(r)), msgs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(names: &[(u64, &str)]) -> Vec<(u64, Url)> {
        let base = Url::parse("http://h/live/index.m3u8").unwrap();
        names
            .iter()
            .map(|&(s, n)| (s, base.join(n).unwrap()))
            .collect()
    }

    #[test]
    fn digits_follow_the_width() {
        assert_eq!(parse_digits("0412", 4), Some(412));
        assert_eq!(parse_digits("12345", 4), Some(12_345));
        assert_eq!(parse_digits("01234", 4), None);
        assert_eq!(parse_digits("412", 4), None);
        assert_eq!(parse_digits("0", 0), Some(0));
        assert_eq!(parse_digits("07", 0), None);
        assert_eq!(parse_digits("99999999999999999999", 0), None);
        assert_eq!(parse_digits("", 0), None);
    }

    #[test]
    fn last_consistent_run_is_chosen() {
        let p = infer_from(&entries(&[(5, "v2_seg5.ts"), (6, "v2_seg6.ts")])).unwrap();
        assert_eq!((p.prefix.as_str(), p.suffix.as_str()), ("v2_seg", ".ts"));
        assert_eq!(p.name(7), "v2_seg7.ts");
    }

    #[test]
    fn different_directories_give_no_pattern() {
        assert_eq!(
            infer_from(&entries(&[(1, "a/s1.ts"), (2, "b/s2.ts")])),
            None
        );
        assert_eq!(infer_from(&entries(&[(1, "s1.ts")])), None);
    }

    #[test]
    fn hostile_offsets_do_not_overflow() {
        let p = UriPattern {
            prefix: "s".into(),
            width: 0,
            suffix: ".ts".into(),
            offset: i64::MIN,
            step: 1,
        };
        assert_eq!(p.number(0), None);
        assert_eq!(p.seq(u64::MAX), None);
        let p = UriPattern {
            offset: i64::MAX,
            ..p
        };
        assert_eq!(p.number(u64::MAX), None);
    }

    #[test]
    fn caller_built_huge_width_is_bounded() {
        let p = UriPattern {
            prefix: "s".into(),
            width: usize::MAX,
            suffix: ".ts".into(),
            offset: 0,
            step: 1,
        };
        assert!(!p.is_valid());
        assert_eq!(p.name(5), format!("s{:019}.ts", 5));
    }

    /// Résolveur qui panique au sondage d'un seul numéro (les autres fils restent vivants : sans
    /// rattrapage, le lot attendrait ce résultat sans fin).
    struct Panicky;
    impl Resolver for Panicky {
        fn open(&self, _: &Location) -> Result<ma_io::Source, IoError> {
            Err(IoError::InvalidData("test"))
        }
        fn allows_local_files(&self) -> bool {
            false
        }
        fn exists(&self, loc: &Location) -> Result<bool, IoError> {
            assert!(
                !matches!(loc, Location::Url(u) if u.path().ends_with("seg1.ts")),
                "sondage"
            );
            Ok(true)
        }
    }

    #[test]
    fn panicking_resolver_does_not_hang_the_probe() {
        let r: Arc<dyn Resolver> = Arc::new(Panicky);
        let base = Url::parse("http://h/v/seg5.ts").unwrap();
        let cancel = AtomicBool::new(false);
        let mut prober = Prober::new(&r, &cancel, &base);
        let urls: Vec<Option<Url>> = (0..4)
            .map(|k| Some(base.join(&format!("seg{k}.ts")).unwrap()))
            .collect();
        let t0 = std::time::Instant::now();
        assert_eq!(prober.probe(&urls).unwrap(), vec![true, false, true, true]);
        assert!(t0.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn walk_keeps_isolated_gaps_and_stops_after_three() {
        let present = [true, false, true, false, false, false, true];
        let cands: Vec<u64> = (0..present.len() as u64).collect();
        let mut oracle = |b: &[u64]| {
            Ok(b.iter()
                .map(|&n| present[usize::try_from(n).unwrap()])
                .collect())
        };
        assert_eq!(walk(&cands, u64::MAX, &mut oracle).unwrap(), vec![0, 1, 2]);
        assert_eq!(walk(&cands, 1, &mut oracle).unwrap(), vec![0]);
    }
}
