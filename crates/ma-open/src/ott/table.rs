//! Table des segments d'une variante (`SEG.TABLE.01`) : une ligne par segment listé (ou
//! reconstitué), sa plage dans la ressource virtuelle et dans l'origine, ses marques et son
//! état. Les plages sont fixées à la construction ; seuls les états et la marque
//! `after_missing` changent ensuite (verrou court).
//!
//! **Sections d'initialisation** (`EXT-X-MAP`, fMP4) : une ligne d'init ([`InitRow`]) par
//! changement d'init dans l'ordre de la playlist ; ses octets sont placés dans la ressource
//! virtuelle juste avant le 1er segment qui l'emploie. Un changement d'init (sauf le 1er init, en
//! tête) pose une discontinuité déclarée au début de l'init et la marque `init_change` du segment.
//! Un init absent rend absents les segments qui l'emploient (sans lui, leurs octets sont
//! illisibles). Les inits ont leurs propres clés dans le cache ([`Piece::key`]).

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ma_core::{Discontinuities, Family, Message, Param, Severity};
use ma_hls::ByteRange;
use ma_io::NetErrorKind;
use ma_store::SegCache;
use url::Url;

use super::copy::open::LocalCopy;

use super::{MAX_SEGMENTS, OttFormat, shown_url};

/// Provenance d'un segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SegmentOrigin {
    /// Listé par la playlist, à cette ligne (à partir de 1) ; DASH : ligne du `SegmentURL`, ou
    /// celle du `SegmentBase` pour une référence de son `sidx`.
    Listed { line: u32 },
    /// Reconstitué (absent de la playlist).
    Reconstructed,
    /// Calculé d'un `SegmentTemplate` (DASH).
    Computed,
}

/// Place d'un segment dans un MPD DASH.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DashSeg {
    /// Rang de sa Period (à partir de 0).
    pub period: u32,
    /// `$Number$` (modèle), ou numéro de la liste ; `None` pour une référence d'un `sidx`.
    pub number: Option<u64>,
    /// `$Time$` ; `None` hors d'un modèle.
    pub time: Option<u64>,
}

/// Clé de chiffrement en vigueur sur un segment (copie à plat de `ma_hls::Key`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyInfo {
    /// `METHOD`, tel qu'écrit.
    pub method: String,
    pub uri: Option<String>,
    pub iv: Option<[u8; 16]>,
    pub keyformat: Option<String>,
}

/// Segment à lire, tel que le manifeste le décrit.
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentPlan {
    /// Numéro de séquence ; DASH : `(period << 32) | rang dans la Period` (clé d'alignement,
    /// jamais montrée).
    pub seq: u64,
    /// URI résolue.
    pub uri: Url,
    pub origin: SegmentOrigin,
    /// Début déclaré (somme des `EXTINF` précédents), en secondes ; `None` : segment reconstitué.
    pub declared_start: Option<f64>,
    /// `EXTINF`, en secondes ; `None` : segment reconstitué.
    pub declared_duration: Option<f64>,
    /// `EXT-X-BYTERANGE` : plage dans la ressource d'origine.
    pub byterange: Option<ByteRange>,
    /// `EXT-X-DISCONTINUITY` précède ce segment.
    pub discontinuity: bool,
    /// `EXT-X-GAP` : déclaré absent par la playlist, jamais demandé au serveur.
    pub gap: bool,
    /// Clé en vigueur, partagée par tous les segments qui l'ont (une allocation par clé).
    pub key: Option<Arc<KeyInfo>>,
    /// Section d'initialisation du segment : rang dans la liste des inits
    /// ([`super::SegmentedSource::build_with_inits`]) ; `None` pour un TS.
    pub init: Option<u32>,
    /// Place dans le MPD ; `None` pour HLS.
    pub dash: Option<DashSeg>,
}

/// Section d'initialisation (`EXT-X-MAP`) à lire, telle que le manifeste la décrit.
#[derive(Debug, Clone, PartialEq)]
pub struct InitPlan {
    /// URI résolue.
    pub uri: Url,
    /// `BYTERANGE` de `EXT-X-MAP` : plage dans la ressource d'origine.
    pub byterange: Option<ByteRange>,
}

/// Ligne d'une section d'initialisation ([`SegmentTable::inits`]).
#[derive(Debug, Clone, PartialEq)]
pub struct InitRow {
    /// Rang dans la liste des inits (à partir de 0).
    pub index: u32,
    /// URI résolue, entière (identifiants et chaîne de requête compris).
    pub uri: String,
    /// Plage dans la ressource virtuelle (vide : init absent au dimensionnement).
    pub virt: Range<u64>,
    /// Plage dans la ressource d'origine (`None` : taille inconnue, init absent).
    pub source_range: Option<Range<u64>>,
    pub state: SegmentState,
}

/// État d'un segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SegmentState {
    /// Pas encore lu.
    Unread,
    /// Dans le cache de l'espace de travail.
    Cached,
    /// Lu, mais pas (ou plus) en cache.
    Read,
    /// Injoignable (au dimensionnement : aucun octet virtuel ; à la lecture : octets gardés,
    /// sautés par le lecteur).
    Missing { kind: NetErrorKind },
}

/// Marques d'un segment (interface fixée par le plan M8a, Tâche 7).
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SegmentMarks {
    /// `EXT-X-DISCONTINUITY`.
    pub discontinuity: bool,
    /// Changement de section d'initialisation (`EXT-X-MAP`) : l'init du segment diffère de celui
    /// du segment précédent ; ses octets précèdent le segment.
    pub init_change: bool,
    /// Changement de Period (DASH) : 1er segment d'une Period autre que celle du précédent.
    pub period_change: bool,
    /// Suit un segment absent.
    pub after_missing: bool,
}

/// Ligne de la table.
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentRow {
    /// Rang dans la variante (à partir de 0).
    pub index: u32,
    pub seq: u64,
    /// URI résolue, entière (identifiants et chaîne de requête compris).
    pub uri: String,
    pub origin: SegmentOrigin,
    pub declared_start: Option<f64>,
    pub declared_duration: Option<f64>,
    /// Plage dans la ressource virtuelle (vide : segment absent au dimensionnement).
    pub virt: Range<u64>,
    /// Plage dans la ressource d'origine (`None` : taille inconnue, segment absent).
    pub source_range: Option<Range<u64>>,
    /// Section d'initialisation du segment ([`SegmentTable::inits`]) ; `None` pour un TS.
    pub init: Option<u32>,
    /// Place dans le MPD ; `None` pour HLS.
    pub dash: Option<DashSeg>,
    pub marks: SegmentMarks,
    pub key: Option<KeyInfo>,
    /// Déclaré absent par la playlist (`EXT-X-GAP`) : `state` est `Missing` sans qu'aucune requête
    /// ne soit partie, et ce n'est pas un défaut.
    pub gap: bool,
    pub state: SegmentState,
}

/// Partie fixe d'une ligne.
#[allow(clippy::struct_excessive_bools)] // marques indépendantes
#[derive(Debug)]
pub(crate) struct Fixed {
    pub(crate) seq: u64,
    pub(crate) url: Url,
    pub(crate) origin: SegmentOrigin,
    pub(crate) declared_start: Option<f64>,
    pub(crate) declared_duration: Option<f64>,
    pub(crate) virt: Range<u64>,
    pub(crate) source_range: Option<Range<u64>>,
    /// Le segment est toute sa ressource (pas d'`EXT-X-BYTERANGE`).
    pub(crate) whole: bool,
    pub(crate) discontinuity: bool,
    /// Déclaré absent par la playlist (`EXT-X-GAP`).
    pub(crate) gap: bool,
    /// Clé partagée par les segments consécutifs qui ont la même.
    pub(crate) key: Option<Arc<KeyInfo>>,
    /// Section d'initialisation (rang dans `inits`).
    pub(crate) init: Option<u32>,
    /// L'init diffère de celui du segment précédent (ses octets précèdent le segment).
    pub(crate) init_change: bool,
    /// Place dans le MPD ; `None` pour HLS.
    pub(crate) dash: Option<DashSeg>,
}

impl Fixed {
    /// Numéro montré de la ligne : numéro de séquence en HLS ; `$Number$`, à défaut `$Time$`, à
    /// défaut rang dans la Period en DASH.
    pub(crate) fn shown_number(&self) -> u64 {
        match &self.dash {
            None => self.seq,
            Some(d) => d
                .number
                .or(d.time)
                .unwrap_or(self.seq & u64::from(u32::MAX)),
        }
    }
}

/// Partie fixe d'une section d'initialisation.
#[derive(Debug)]
pub(crate) struct InitFixed {
    pub(crate) url: Url,
    pub(crate) virt: Range<u64>,
    pub(crate) source_range: Option<Range<u64>>,
    /// L'init est toute sa ressource (pas de `BYTERANGE`).
    pub(crate) whole: bool,
}

/// Morceau de la ressource virtuelle : un segment, ou une section d'initialisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Piece {
    Seg(u32),
    Init(u32),
}

impl Piece {
    /// Clé du cache et des lectures en cours : le rang pour un segment, [`MAX_SEGMENTS`] plus le
    /// rang pour un init (jamais celle d'un segment).
    pub(crate) fn key(self) -> u32 {
        match self {
            Piece::Seg(i) => i,
            Piece::Init(k) => MAX_SEGMENTS.saturating_add(k),
        }
    }
}

/// Partie variable d'une ligne. `Cached` n'est pas retenu : il se lit dans le cache.
#[derive(Debug, Clone)]
struct Dyn {
    state: SegmentState,
    after_missing: bool,
}

/// Chemin d'une adresse `file://`.
pub(crate) fn local_path(u: &Url) -> Option<PathBuf> {
    (u.scheme() == "file").then(|| u.to_file_path().ok())?
}

/// Table des segments d'une variante (voir le module).
pub struct SegmentTable {
    fixed: Vec<Fixed>,
    /// Lignes du manifeste, sans les segments reconstitués avant et après elles.
    listed: Range<usize>,
    dynamic: Mutex<Vec<Dyn>>,
    inits: Vec<InitFixed>,
    /// État de chaque init (`Cached` jamais retenu : il se lit dans le cache).
    init_states: Mutex<Vec<SegmentState>>,
    total: u64,
    disc: Arc<Discontinuities>,
    cache: Arc<SegCache>,
    messages: Mutex<Vec<Message>>,
    cache_full_reported: AtomicBool,
    /// Morceaux obtenus de leur source, donc pas du cache.
    fetched: AtomicU64,
    /// Copie locale d'où viennent les segments.
    copy: Option<Arc<LocalCopy>>,
}

impl std::fmt::Debug for SegmentTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SegmentTable")
            .field("len", &self.fixed.len())
            .field("total", &self.total)
            .finish_non_exhaustive()
    }
}

impl SegmentTable {
    /// Table de lignes déjà dimensionnées : `missing[i]` donne l'échec du dimensionnement du
    /// segment `i` (sa plage virtuelle est vide), `init_missing[k]` celui de l'init `k`. Les
    /// discontinuités sont les débuts des segments marqués et de ceux qui suivent un absent, et
    /// les débuts des inits qui changent (voir le module).
    pub(crate) fn new(
        fixed: Vec<Fixed>,
        missing: &[Option<NetErrorKind>],
        inits: Vec<InitFixed>,
        init_missing: &[Option<NetErrorKind>],
        cache: Arc<SegCache>,
    ) -> SegmentTable {
        let mut dynamic = Vec::with_capacity(fixed.len());
        let (mut disc, mut lost) = (Vec::new(), Vec::new());
        let mut prev_missing = false;
        for (i, (f, m)) in fixed.iter().zip(missing).enumerate() {
            // Changement d'init (pas celui de tête) : discontinuité au début de l'init.
            if let Some(init) = f.init.filter(|_| f.init_change && i > 0)
                && let Some(x) = inits.get(init as usize)
            {
                disc.push(x.virt.start);
            }
            if prev_missing {
                lost.push(f.virt.start);
            } else if f.discontinuity {
                disc.push(f.virt.start);
            }
            dynamic.push(Dyn {
                state: match m {
                    Some(kind) => SegmentState::Missing { kind: kind.clone() },
                    None => SegmentState::Unread,
                },
                after_missing: prev_missing,
            });
            prev_missing = m.is_some();
        }
        let total = fixed
            .last()
            .map_or(0, |f| f.virt.end)
            .max(inits.last().map_or(0, |x| x.virt.end));
        let init_states = init_missing
            .iter()
            .map(|m| match m {
                Some(kind) => SegmentState::Missing { kind: kind.clone() },
                None => SegmentState::Unread,
            })
            .collect();
        let known = |f: &Fixed| f.origin != SegmentOrigin::Reconstructed;
        let first = fixed.iter().position(known).unwrap_or(0);
        let listed = first..fixed.iter().rposition(known).map_or(first, |k| k + 1);
        SegmentTable {
            listed,
            fixed,
            dynamic: Mutex::new(dynamic),
            inits,
            init_states: Mutex::new(init_states),
            total,
            disc: Discontinuities::with_lost(disc, &lost),
            cache,
            messages: Mutex::new(Vec::new()),
            cache_full_reported: AtomicBool::new(false),
            fetched: AtomicU64::new(0),
            copy: None,
        }
    }

    fn dynamic(&self) -> std::sync::MutexGuard<'_, Vec<Dyn>> {
        self.dynamic.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Segments pris à `copy`.
    pub(crate) fn of_copy(mut self, copy: Option<Arc<LocalCopy>>) -> SegmentTable {
        self.copy = copy;
        self
    }

    /// `is` vrai d'un des fichiers locaux de la table, segments et sections d'initialisation. Rien n'est lu.
    pub fn any_local_file(&self, is: &mut dyn FnMut(&Path) -> bool) -> bool {
        self.urls().filter_map(local_path).any(|p| is(&p))
    }

    /// Adresses des segments et des sections d'initialisation.
    fn urls(&self) -> impl Iterator<Item = &Url> {
        let segments = self.fixed.iter().map(|f| &f.url);
        segments.chain(self.inits.iter().map(|i| &i.url))
    }

    /// L'échec du segment `i` est celui d'une copie locale, figé : aucun serveur n'est interrogé.
    pub(crate) fn is_settled(&self, i: u32) -> bool {
        let copy = self.copy.as_ref();
        copy.is_some_and(|c| !c.is_remote(&self.fixed(i).url))
    }

    /// Nombre de lignes.
    #[must_use]
    pub fn len(&self) -> u32 {
        u32::try_from(self.fixed.len()).unwrap_or(u32::MAX)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.fixed.is_empty()
    }

    /// Place dans le MPD et provenance de chaque ligne, dans l'ordre (vide pour HLS).
    pub fn dash_places(&self) -> impl Iterator<Item = (DashSeg, SegmentOrigin)> + '_ {
        self.fixed.iter().filter_map(|f| Some((f.dash?, f.origin)))
    }

    /// DASH : ligne du segment du MPD (pas reconstitué) que les messages du contrôle nomment
    /// `segment` dans la Period `period` : son `$Number$`, sinon son rang dans la Period. Deux
    /// recherches dichotomiques : les Period, puis les numéros d'une Period, se suivent.
    #[must_use]
    pub fn dash_index(&self, period: u32, segment: u64) -> Option<u32> {
        let rows = &self.fixed[self.listed.clone()];
        let key = |f: &Fixed| {
            let d = f.dash?;
            Some((d.period, d.number.unwrap_or(f.seq & u64::from(u32::MAX))))
        };
        let at = rows.partition_point(|f| key(f) < Some((period, segment)));
        (key(rows.get(at)?) == Some((period, segment)))
            .then(|| u32::try_from(self.listed.start + at).ok())?
    }

    /// HLS : ligne du numéro de séquence `seq`. La numérotation croît, avec des trous (URI
    /// illisible).
    #[must_use]
    pub fn seq_index(&self, seq: u64) -> Option<u32> {
        let i = self.fixed.partition_point(|f| f.seq < seq);
        let found = self.fixed.get(i)?.seq == seq;
        found.then(|| u32::try_from(i).ok())?
    }

    /// Lignes `from..from + count` (moins à la fin de la table).
    #[must_use]
    pub fn rows(&self, from: u32, count: u32) -> Vec<SegmentRow> {
        let start = (from as usize).min(self.fixed.len());
        let end = start.saturating_add(count as usize).min(self.fixed.len());
        let dynamic = self.dynamic()[start..end].to_vec();
        (start..end)
            .zip(dynamic)
            .map(|(i, d)| self.row_with(i, d))
            .collect()
    }

    /// Ligne `i` (qui existe).
    pub(crate) fn row(&self, i: u32) -> SegmentRow {
        let d = self.dynamic()[i as usize].clone();
        self.row_with(i as usize, d)
    }

    fn row_with(&self, i: usize, d: Dyn) -> SegmentRow {
        let f = &self.fixed[i];
        let index = u32::try_from(i).unwrap_or(u32::MAX);
        let state = match d.state {
            SegmentState::Missing { .. } => d.state,
            _ if self.cache.contains(index) => SegmentState::Cached,
            SegmentState::Cached => SegmentState::Read,
            s => s,
        };
        SegmentRow {
            index,
            seq: f.seq,
            uri: shown_url(&f.url),
            origin: f.origin,
            declared_start: f.declared_start,
            declared_duration: f.declared_duration,
            virt: f.virt.clone(),
            source_range: f.source_range.clone(),
            init: f.init,
            dash: f.dash,
            marks: SegmentMarks {
                discontinuity: f.discontinuity,
                init_change: f.init_change && i > 0,
                period_change: self.period_change(i),
                after_missing: d.after_missing,
            },
            key: f.key.as_deref().cloned(),
            gap: f.gap,
            state,
        }
    }

    /// Le segment `i` ouvre une autre Period que celle du segment précédent (DASH).
    fn period_change(&self, i: usize) -> bool {
        let period = |k: usize| self.fixed[k].dash.map(|d| d.period);
        i > 0 && period(i).is_some() && period(i) != period(i - 1)
    }

    /// Format du manifeste dont vient la table (famille de ses messages, R6).
    pub(crate) fn format(&self) -> OttFormat {
        if self.fixed.iter().any(|f| f.dash.is_some()) {
            OttFormat::Dash
        } else {
            OttFormat::Hls
        }
    }

    pub(crate) fn fixed(&self, i: u32) -> &Fixed {
        &self.fixed[i as usize]
    }

    /// Sections d'initialisation, dans l'ordre de la ressource virtuelle (vide pour un TS).
    #[must_use]
    pub fn inits(&self) -> Vec<InitRow> {
        let states = self.init_states().clone();
        self.inits
            .iter()
            .zip(states)
            .enumerate()
            .map(|(k, (x, state))| {
                let index = u32::try_from(k).unwrap_or(u32::MAX);
                let state = match state {
                    SegmentState::Missing { .. } => state,
                    _ if self.cache.contains(Piece::Init(index).key()) => SegmentState::Cached,
                    s => s,
                };
                InitRow {
                    index,
                    uri: shown_url(&x.url),
                    virt: x.virt.clone(),
                    source_range: x.source_range.clone(),
                    state,
                }
            })
            .collect()
    }

    fn init_states(&self) -> std::sync::MutexGuard<'_, Vec<SegmentState>> {
        self.init_states
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Morceau non vide qui contient l'octet virtuel `offset`.
    pub(crate) fn piece_at(&self, offset: u64) -> Option<Piece> {
        if let Some(i) = self.seg_at(offset) {
            return Some(Piece::Seg(i));
        }
        self.init_at(offset).map(Piece::Init)
    }

    /// Init non vide qui contient l'octet virtuel `offset`.
    fn init_at(&self, offset: u64) -> Option<u32> {
        let k = self.inits.partition_point(|x| x.virt.end <= offset);
        let x = self.inits.get(k)?;
        (x.virt.start <= offset && offset < x.virt.end).then(|| u32::try_from(k).ok())?
    }

    /// Segment (non vide) qui contient l'octet virtuel `offset`.
    fn seg_at(&self, offset: u64) -> Option<u32> {
        let i = self.fixed.partition_point(|f| f.virt.end <= offset);
        let f = self.fixed.get(i)?;
        (f.virt.start <= offset && offset < f.virt.end).then(|| u32::try_from(i).ok())?
    }

    /// Plage virtuelle du morceau `p`.
    pub(crate) fn piece_virt(&self, p: Piece) -> Range<u64> {
        match p {
            Piece::Seg(i) => self.fixed[i as usize].virt.clone(),
            Piece::Init(k) => self.inits[k as usize].virt.clone(),
        }
    }

    /// URI, plage d'origine et « ressource entière » du morceau `p`.
    pub(crate) fn piece_origin(&self, p: Piece) -> (&Url, Option<Range<u64>>, bool) {
        match p {
            Piece::Seg(i) => {
                let f = &self.fixed[i as usize];
                (&f.url, f.source_range.clone(), f.whole)
            }
            Piece::Init(k) => {
                let x = &self.inits[k as usize];
                (&x.url, x.source_range.clone(), x.whole)
            }
        }
    }

    /// État retenu du morceau `p`.
    pub(crate) fn piece_state(&self, p: Piece) -> SegmentState {
        match p {
            Piece::Seg(i) => self.state(i),
            Piece::Init(k) => self.init_states()[k as usize].clone(),
        }
    }

    /// Morceaux obtenus de leur source jusqu'ici (serveur, partage) : le nombre n'avance que si elle a
    /// répondu, pas quand le cache suffit.
    pub(crate) fn fetched(&self) -> u64 {
        self.fetched.load(Ordering::SeqCst)
    }

    pub(crate) fn count_fetched(&self) {
        self.fetched.fetch_add(1, Ordering::SeqCst);
    }

    /// Morceau `p` lu (sauf s'il est déjà marqué absent).
    pub(crate) fn mark_piece_read(&self, p: Piece) {
        match p {
            Piece::Seg(i) => self.mark_read(i),
            Piece::Init(k) => {
                let mut states = self.init_states();
                let s = &mut states[k as usize];
                if !matches!(s, SegmentState::Missing { .. }) {
                    *s = SegmentState::Read;
                }
            }
        }
    }

    /// Début du morceau qui suit le segment `i` : l'init du segment `i + 1` s'il en change (et
    /// n'est pas vide), sinon le segment `i + 1` ; `None` sans segment suivant.
    fn next_piece_start(&self, i: u32) -> Option<u64> {
        let next = self.fixed.get(i as usize + 1)?;
        let init = next
            .init
            .filter(|_| next.init_change)
            .and_then(|k| self.inits.get(k as usize))
            .filter(|x| !x.virt.is_empty());
        Some(init.map_or(next.virt.start, |x| x.virt.start))
    }

    /// Segment qui contient l'octet virtuel `offset` (jamais un segment vide) ; octet d'un init
    /// (fMP4) : le segment qu'il précède (contexte `segment` d'un constat sur l'init).
    #[must_use]
    pub fn locate(&self, offset: u64) -> Option<u32> {
        if let Some(i) = self.seg_at(offset) {
            return Some(i);
        }
        let k = self.init_at(offset)?;
        self.segment_from(self.inits[k as usize].virt.end)
    }

    /// Premier segment non vide qui contient l'octet virtuel `offset` ou le suit.
    pub(crate) fn segment_from(&self, offset: u64) -> Option<u32> {
        let i = self.fixed.partition_point(|f| f.virt.end <= offset);
        let k = self.fixed[i..].iter().position(|f| !f.virt.is_empty())?;
        u32::try_from(i + k).ok()
    }

    /// Octets virtuels où commence un segment marqué (discontinuité, ou suite d'un segment
    /// absent). Grandit quand un segment est perdu à la lecture.
    #[must_use]
    pub fn discontinuities(&self) -> Arc<Discontinuities> {
        Arc::clone(&self.disc)
    }

    /// Taille de la ressource virtuelle.
    #[must_use]
    pub fn total_len(&self) -> u64 {
        self.total
    }

    /// Messages à remettre au rapport (chacun une fois), vidés par l'appel : `store-cache-full`
    /// au premier segment refusé par le cache.
    #[must_use]
    pub fn take_messages(&self) -> Vec<Message> {
        std::mem::take(&mut *self.messages.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Cache plein : `store-cache-full`, une seule fois pour la table.
    pub(crate) fn report_cache_full(&self) {
        if self.cache_full_reported.swap(true, Ordering::SeqCst) {
            return;
        }
        let max_mib = self.cache.max_bytes().unwrap_or(0) >> 20;
        let msg = Message::new(&ma_store::CACHE_FULL, Severity::Warning, Family::File, "")
            .param("max", Param::UInt(max_mib));
        self.messages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(msg);
    }

    /// État retenu du segment `i`.
    pub(crate) fn state(&self, i: u32) -> SegmentState {
        self.dynamic()[i as usize].state.clone()
    }

    /// Segment `i` lu (sauf s'il est déjà marqué absent).
    pub(crate) fn mark_read(&self, i: u32) {
        let mut d = self.dynamic();
        let row = &mut d[i as usize];
        if !matches!(row.state, SegmentState::Missing { .. }) {
            row.state = SegmentState::Read;
        }
    }

    /// Segment `i` perdu à la lecture : `Missing`, `after_missing` sur le suivant, dont le début
    /// (celui de son init s'il en change) entre dans les discontinuités et est rendu (`None` : pas
    /// de segment suivant).
    pub(crate) fn mark_missing(&self, i: u32, kind: NetErrorKind) -> Option<u64> {
        self.lose(i, kind, self.fixed[i as usize].virt.start)
    }

    /// [`Self::mark_missing`] : octets perdus à partir de `from`.
    fn lose(&self, i: u32, kind: NetErrorKind, from: u64) -> Option<u64> {
        {
            let mut d = self.dynamic();
            d[i as usize].state = SegmentState::Missing { kind };
            d.get_mut(i as usize + 1)?.after_missing = true;
        }
        let next = self.next_piece_start(i)?;
        self.disc.push(from..next);
        Some(next)
    }

    /// Init `k` perdu à la lecture : lui et les segments qui l'emploient passent `Missing`
    /// (illisibles sans lui) ; comme [`Self::mark_missing`] pour le dernier d'entre eux.
    pub(crate) fn mark_init_missing(&self, k: u32, kind: NetErrorKind) -> Option<u64> {
        self.init_states()[k as usize] = SegmentState::Missing { kind: kind.clone() };
        let users: Vec<u32> = (0..self.len())
            .filter(|&i| self.fixed[i as usize].init == Some(k))
            .collect();
        let last = *users.last()?;
        {
            let mut d = self.dynamic();
            for &i in &users {
                if !matches!(d[i as usize].state, SegmentState::Missing { .. }) {
                    d[i as usize].state = SegmentState::Missing { kind: kind.clone() };
                }
            }
        }
        self.lose(last, kind, self.inits[k as usize].virt.start)
    }
}
