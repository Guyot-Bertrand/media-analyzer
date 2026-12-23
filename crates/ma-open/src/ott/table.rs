//! Table des segments d'une variante (`SEG.TABLE.01`) : une ligne par segment listé (ou
//! reconstitué), sa plage dans la ressource virtuelle et dans l'origine, ses marques et son
//! état. Les plages sont fixées à la construction ; seuls les états et la marque
//! `after_missing` changent ensuite (verrou court).

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ma_core::{Discontinuities, Family, Message, Param, Severity};
use ma_hls::ByteRange;
use ma_io::NetErrorKind;
use ma_store::SegCache;
use url::Url;

use super::shown_url;

/// Provenance d'un segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SegmentOrigin {
    /// Listé par la playlist, à cette ligne (à partir de 1).
    Listed { line: u32 },
    /// Reconstitué (absent de la playlist).
    Reconstructed,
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
    /// Clé en vigueur, partagée par tous les segments qui l'ont (une allocation par clé).
    pub key: Option<Arc<KeyInfo>>,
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
    /// Changement de section d'initialisation (`EXT-X-MAP`) ; jamais en M8 (TS seul).
    pub init_change: bool,
    /// Changement de période (DASH) ; jamais en M8.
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
    /// Ligne de la section d'initialisation ; `None` en M8 (TS seul).
    pub init: Option<u32>,
    pub marks: SegmentMarks,
    pub key: Option<KeyInfo>,
    pub state: SegmentState,
}

/// Partie fixe d'une ligne.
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
    /// Clé partagée par les segments consécutifs qui ont la même.
    pub(crate) key: Option<Arc<KeyInfo>>,
}

/// Partie variable d'une ligne. `Cached` n'est pas retenu : il se lit dans le cache.
#[derive(Debug, Clone)]
struct Dyn {
    state: SegmentState,
    after_missing: bool,
}

/// Table des segments d'une variante (voir le module).
pub struct SegmentTable {
    fixed: Vec<Fixed>,
    dynamic: Mutex<Vec<Dyn>>,
    total: u64,
    disc: Arc<Discontinuities>,
    cache: Arc<SegCache>,
    messages: Mutex<Vec<Message>>,
    cache_full_reported: AtomicBool,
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
    /// segment `i` (sa plage virtuelle est vide). Les discontinuités sont les débuts des segments
    /// marqués et de ceux qui suivent un absent.
    pub(crate) fn new(
        fixed: Vec<Fixed>,
        missing: &[Option<NetErrorKind>],
        cache: Arc<SegCache>,
    ) -> SegmentTable {
        let mut dynamic = Vec::with_capacity(fixed.len());
        let mut disc = Vec::new();
        let mut prev_missing = false;
        for (f, m) in fixed.iter().zip(missing) {
            if f.discontinuity || prev_missing {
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
        let total = fixed.last().map_or(0, |f| f.virt.end);
        SegmentTable {
            fixed,
            dynamic: Mutex::new(dynamic),
            total,
            disc: Discontinuities::new(disc),
            cache,
            messages: Mutex::new(Vec::new()),
            cache_full_reported: AtomicBool::new(false),
        }
    }

    fn dynamic(&self) -> std::sync::MutexGuard<'_, Vec<Dyn>> {
        self.dynamic.lock().unwrap_or_else(PoisonError::into_inner)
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
            init: None,
            marks: SegmentMarks {
                discontinuity: f.discontinuity,
                init_change: false,
                period_change: false,
                after_missing: d.after_missing,
            },
            key: f.key.as_deref().cloned(),
            state,
        }
    }

    pub(crate) fn fixed(&self, i: u32) -> &Fixed {
        &self.fixed[i as usize]
    }

    /// Segment qui contient l'octet virtuel `offset` (jamais un segment vide).
    #[must_use]
    pub fn locate(&self, offset: u64) -> Option<u32> {
        let i = self.fixed.partition_point(|f| f.virt.end <= offset);
        let f = self.fixed.get(i)?;
        (f.virt.start <= offset && offset < f.virt.end).then(|| u32::try_from(i).ok())?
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
    /// entre dans les discontinuités et est rendu (`None` : pas de segment suivant).
    pub(crate) fn mark_missing(&self, i: u32, kind: NetErrorKind) -> Option<u64> {
        let next = {
            let mut d = self.dynamic();
            d[i as usize].state = SegmentState::Missing { kind };
            let next = d.get_mut(i as usize + 1)?;
            next.after_missing = true;
            self.fixed[i as usize + 1].virt.start
        };
        self.disc.push(next);
        Some(next)
    }
}
