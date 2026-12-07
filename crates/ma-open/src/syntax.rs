//! Arbres syntaxiques d'une image à la demande ([`SyntaxAccess`]), pour un TS et pour un ES brut ;
//! données de séquence et d'image ([`SyntaxAccess::data`], [`SyntaxAccess::stats`]).
//!
//! [`SyntaxAccess::frame`] relit l'entrée d'index (`AuSource::read_au`), les jeux de paramètres
//! en vigueur à cette image (`Store::param_sets_at`, D3) et rend [`ma_es::au_syntax`]. Rien
//! n'est gardé entre deux appels : un saut avant ou arrière donne les jeux de l'image demandée,
//! jamais « le dernier lu ».
//!
//! Correspondance avec le fichier : en ES brut, octet du fichier = début de l'entrée +
//! `AuUnit::offset` + octet dans l'unité. En TS, la vue hexadécimale montre les octets de l'ES
//! ([`FrameSyntax::au`]) ; la position de chaque octet dans les paquets relève de la fenêtre de
//! paquets (M10).
//!
//! POC (D8) : calculé depuis le dernier point de reprise de l'index (`rap != RapKind::None`,
//! l'entrée 0 à défaut), avec l'état d'un décodeur qui démarre là, sur au plus
//! [`MAX_POC_WALK`] images. Le dernier parcours est gardé (un seul, sous verrou) : une demande
//! plus loin dans la même séquence le prolonge.
//!
//! **Pendant l'indexation** : une entrée est lisible dès sa publication (en mémoire), une ligne
//! `param_sets` seulement quand l'écrivain a validé son lot. [`SyntaxAccess::frame`],
//! [`SyntaxAccess::data`] et le parcours de POC lisent les jeux par la base : sur l'entrée la plus
//! récente, à un point de redéfinition, l'arbre de gauche peut montrer le jeu précédent, ou un
//! parcours de POC être construit sans ses jeux (et gardé) tant que l'écrivain est en retard.
//! Jamais observé (revue finale de M4 : environ 4 400 lectures de l'entrée la plus récente
//! pendant l'indexation de `mpts_long` et `uhd_big`, aucune différence après) ; une fois
//! l'indexation finie, chaque réponse est exacte. Contrat à reprendre avec l'API de requêtes (M5).

use ma_core::{
    AuReadError, AuSource, Codec, FrameEntry, PTS_HZ, PicInfo, PtsOrder, RapKind, Ratio, SeqInfo,
    SliceGrid, TileGrid,
};
use ma_es::{AuData, AuSyntax, PocWalker, StoredParam, au_data, au_syntax};
use ma_store::{ParamSetRow, Store, StoreError};
use ma_ts::TsAuSource;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::es_file::EsAuSource;

/// Échec de [`SyntaxAccess::frame`].
#[derive(Debug, thiserror::Error)]
pub enum SyntaxError {
    #[error("image hors de l'index")]
    UnknownFrame,
    /// Lecture de l'AU en échec (fichier tronqué ou modifié, base supprimée, autre).
    #[error(transparent)]
    Io(#[from] AuReadError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Syntaxe d'une image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSyntax {
    pub entry: FrameEntry,
    /// Des octets de l'entrée ont été perdus (TS : rupture de continuité, TEI, brouillage).
    pub damaged: bool,
    /// Octets de l'entrée (vue hexadécimale).
    pub au: Vec<u8>,
    pub syntax: AuSyntax,
}

/// Images lues au plus pour calculer un POC (D8) : au-delà du point de reprise, `poc = None`.
pub const MAX_POC_WALK: u32 = 4_096;

/// Données de séquence de la piste (DATA.SEQ.01).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeqStats {
    /// Entrées publiées.
    pub frames: u32,
    /// 90 kHz ; `None` sans horodatage ni fréquence d'images.
    pub duration: Option<i64>,
    /// Octets des entrées × 8 / durée, en bit/s.
    pub mean_bps: Option<u64>,
}

/// Données d'une image (DATA.PIC.01).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameData {
    pub entry: FrameEntry,
    /// Octets de l'entrée.
    pub size: u32,
    /// `PicOrderCntVal` (D8) ; `None` en MPEG-2, pour une image non interprétable, ou à plus de
    /// [`MAX_POC_WALK`] images du point de reprise.
    pub poc: Option<i32>,
    pub pic: PicInfo,
    pub seq: Option<SeqInfo>,
    /// Grilles des tranches : une par image codée de l'entrée (2 pour une paire de champs).
    pub grids: Vec<SliceGrid>,
    /// HEVC : tiles de l'image.
    pub tiles: Option<TileGrid>,
}

/// Entrées lues au plus par [`SyntaxAccess::stats`] pour trouver la fréquence d'images.
const STATS_PROBE: u32 = 16;

/// Parcours de POC gardé : point de reprise, dernière entrée lue et son POC.
struct Walk {
    start: u32,
    pos: Option<u32>,
    poc: Option<i32>,
    walker: PocWalker,
}

/// Lignes `param_sets` vues comme jeux stockés.
fn stored(rows: &[ParamSetRow]) -> Vec<StoredParam<'_>> {
    rows.iter()
        .map(|r| StoredParam {
            kind: r.kind,
            id: r.id,
            serial: r.serial,
            dep: r.dep,
            decode_idx: r.decode_idx,
            offset: r.offset,
            bytes: &r.bytes,
        })
        .collect()
}

/// Source d'AU de la piste.
enum Source {
    Ts(TsAuSource),
    Es(EsAuSource),
}

impl Source {
    fn au(&self) -> &dyn AuSource {
        match self {
            Source::Ts(s) => s,
            Source::Es(s) => s,
        }
    }
}

/// Accès à la syntaxe d'une piste vidéo : codec, piste de la base, source d'AU, base.
pub struct SyntaxAccess {
    codec: Codec,
    track: u16,
    source: Source,
    store: Arc<Store>,
    /// AU lues par cet accès.
    reads: AtomicU64,
    /// Entrées dont [`SyntaxAccess::stats`] a lu la taille.
    sized: AtomicU64,
    walk: Mutex<Option<Walk>>,
    stats: Mutex<StatsCache>,
}

/// Ce que [`SyntaxAccess::stats`] garde d'un appel à l'autre : une entrée publiée ne change
/// plus, seules les suivantes sont lues.
#[derive(Default)]
struct StatsCache {
    /// Entrées `[0, counted)` sommées dans `bytes`.
    counted: u32,
    bytes: u64,
    /// Fréquence d'images, gardée une fois trouvée ; absente, elle est recherchée à chaque appel
    /// (les jeux de paramètres d'une indexation en cours peuvent manquer encore).
    rate: Option<Ratio>,
}

impl SyntaxAccess {
    /// Piste vidéo `source` d'un TS (piste de la base : son PID).
    pub(crate) fn ts(source: TsAuSource, store: Arc<Store>) -> SyntaxAccess {
        SyntaxAccess {
            codec: source.codec(),
            track: source.pid(),
            source: Source::Ts(source),
            store,
            reads: AtomicU64::new(0),
            sized: AtomicU64::new(0),
            walk: Mutex::new(None),
            stats: Mutex::new(StatsCache::default()),
        }
    }

    /// Piste `track` d'un ES brut.
    pub(crate) fn es(source: EsAuSource, track: u16, store: Arc<Store>) -> SyntaxAccess {
        SyntaxAccess {
            codec: source.codec(),
            track,
            source: Source::Es(source),
            store,
            reads: AtomicU64::new(0),
            sized: AtomicU64::new(0),
            walk: Mutex::new(None),
            stats: Mutex::new(StatsCache::default()),
        }
    }

    #[must_use]
    pub fn codec(&self) -> Codec {
        self.codec
    }

    /// Syntaxe de l'image `decode_idx` : octets de l'entrée, jeux en vigueur, unités.
    ///
    /// # Errors
    /// `UnknownFrame` (image non publiée), `Io` (lecture de l'AU), `Store`.
    pub fn frame(&self, decode_idx: u32) -> Result<FrameSyntax, SyntaxError> {
        let au_source = self.source.au();
        let entry = au_source
            .entry(decode_idx)
            .ok_or(SyntaxError::UnknownFrame)?;
        let damaged = match &self.source {
            Source::Ts(s) => s.au_info(decode_idx)?.is_some_and(|a| a.damaged),
            Source::Es(_) => false,
        };
        let mut au = Vec::new();
        self.read_au(decode_idx, &mut au)?;
        let rows = self.store.param_sets_at(self.track, decode_idx)?;
        let syntax = au_syntax(self.codec, &au, &stored(&rows));
        Ok(FrameSyntax {
            entry,
            damaged,
            au,
            syntax,
        })
    }

    /// AU lues par cet accès depuis sa création (arbres, données, parcours de POC, débit) ;
    /// sert aux tests (réutilisation du parcours de POC).
    #[doc(hidden)]
    #[must_use]
    pub fn au_reads(&self) -> u64 {
        self.reads.load(Ordering::Relaxed)
    }

    /// Entrées dont [`Self::stats`] a lu la taille depuis la création de cet accès ; sert aux
    /// tests (cache des statistiques).
    #[doc(hidden)]
    #[must_use]
    pub fn sized_entries(&self) -> u64 {
        self.sized.load(Ordering::Relaxed)
    }

    fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.source.au().read_au(decode_idx, buf)
    }

    /// Données de l'image `decode_idx` : [`ma_es::au_data`] sous les jeux en vigueur, POC
    /// calculé depuis le point de reprise (voir le module). Les octets de l'entrée sont lus une
    /// fois, pour les données et pour le POC.
    ///
    /// # Errors
    /// `UnknownFrame` (image non publiée), `Io` (lecture d'une AU), `Store`.
    pub fn data(&self, decode_idx: u32) -> Result<FrameData, SyntaxError> {
        let entry = self
            .source
            .au()
            .entry(decode_idx)
            .ok_or(SyntaxError::UnknownFrame)?;
        let mut au = Vec::new();
        self.read_au(decode_idx, &mut au)?;
        let rows = self.store.param_sets_at(self.track, decode_idx)?;
        let AuData {
            seq,
            pic,
            grids,
            tiles,
        } = au_data(self.codec, &au, &stored(&rows));
        let poc = self.poc(decode_idx, &au)?;
        Ok(FrameData {
            entry,
            size: u32::try_from(au.len()).unwrap_or(u32::MAX),
            poc,
            pic,
            seq,
            grids,
            tiles,
        })
    }

    /// POC de l'entrée `decode_idx`, dont `au` sont les octets.
    fn poc(&self, decode_idx: u32, au: &[u8]) -> Result<Option<i32>, SyntaxError> {
        if self.codec == Codec::Mpeg2 {
            return Ok(None);
        }
        let src = self.source.au();
        let is_rap = |i: u32| src.entry(i).is_some_and(|e| e.rap != RapKind::None);
        let mut walk = match self.walk.lock() {
            Ok(g) => g,
            Err(poisoned) => {
                // Un parcours interrompu par une panique n'est pas fiable : il est oublié.
                let mut g = poisoned.into_inner();
                *g = None;
                g
            }
        };
        // Point de reprise du parcours gardé, s'il couvre encore l'image : seules les entrées
        // qui le suivent sont à examiner (un point de reprise plus récent l'emporte).
        let kept = walk
            .as_ref()
            .map(|w| w.start)
            .filter(|&s| s <= decode_idx && decode_idx - s < MAX_POC_WALK);
        let start = if let Some(s) = kept {
            (s + 1..=decode_idx).rev().find(|&i| is_rap(i)).unwrap_or(s)
        } else {
            let lowest = decode_idx.saturating_sub(MAX_POC_WALK - 1);
            match (lowest..=decode_idx).rev().find(|&i| is_rap(i)) {
                Some(r) => r,
                None if lowest == 0 => 0,
                None => return Ok(None),
            }
        };
        let resume = walk
            .as_ref()
            .is_some_and(|w| w.start == start && w.pos.is_none_or(|p| p <= decode_idx));
        if !resume {
            let rows = self.store.param_sets_at(self.track, start)?;
            *walk = Some(Walk {
                start,
                pos: None,
                poc: None,
                walker: PocWalker::new(self.codec, &stored(&rows)),
            });
        }
        let Some(w) = walk.as_mut() else {
            unreachable!("parcours créé ci-dessus")
        };
        if w.pos == Some(decode_idx) {
            return Ok(w.poc);
        }
        let mut buf = Vec::new();
        for i in w.pos.map_or(start, |p| p + 1)..decode_idx {
            self.read_au(i, &mut buf)?;
            w.poc = w.walker.next(&buf);
            w.pos = Some(i);
        }
        w.poc = w.walker.next(au);
        w.pos = Some(decode_idx);
        Ok(w.poc)
    }

    /// Octets de l'entrée `decode_idx`, d'après l'index.
    fn entry_size(&self, decode_idx: u32) -> Result<u64, SyntaxError> {
        let size = match &self.source {
            Source::Ts(s) => s.au_info(decode_idx)?.map(|a| a.size),
            Source::Es(s) => s.au_info(decode_idx)?.map(|a| a.size),
        };
        size.map(u64::from).ok_or(SyntaxError::UnknownFrame)
    }

    /// Fréquence d'images de la 1re séquence lisible parmi les premières entrées.
    fn frame_rate(&self, frames: u32) -> Result<Option<Ratio>, SyntaxError> {
        let mut au = Vec::new();
        for i in 0..frames.min(STATS_PROBE) {
            self.read_au(i, &mut au)?;
            let rows = self.store.param_sets_at(self.track, i)?;
            if let Some(seq) = au_data(self.codec, &au, &stored(&rows)).seq {
                return Ok(seq.frame_rate);
            }
        }
        Ok(None)
    }

    /// Nombre d'images, durée et débit moyen de la piste (entrées publiées). Le premier appel lit
    /// la taille de chaque entrée (linéaire : 390 à 460 ms sur les 90 000 images de `mpts_long`) ;
    /// les suivants ne lisent que les entrées publiées depuis. Durée : TS,
    /// dernier PTS de l'index − premier + une durée d'image (de la fréquence d'images, sinon
    /// l'écart moyen) ; ES brut, `frames / frame_rate`.
    ///
    /// # Errors
    /// `Io` (lecture d'une AU), `Store`.
    pub fn stats(&self) -> Result<SeqStats, SyntaxError> {
        let src = self.source.au();
        let (frames, bytes, rate) = {
            let mut c = self
                .stats
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            // Nombre d'entrées lu sous le verrou : un appel concurrent servi avant celui-ci a pu
            // sommer des entrées publiées depuis (`counted` au-delà d'une longueur lue avant le
            // verrou) ; `len` ne décroît pas, donc `counted ≤ frames`.
            let frames = src.len();
            // Seules les entrées publiées depuis l'appel précédent sont lues.
            for i in c.counted..frames {
                c.bytes += self.entry_size(i)?;
                c.counted = i + 1;
                self.sized.fetch_add(1, Ordering::Relaxed);
            }
            if c.rate.is_none() {
                c.rate = self.frame_rate(frames)?;
            }
            (c.counted, c.bytes, c.rate)
        };
        let hz = u128::from(PTS_HZ);
        let tick = |n: u32| {
            rate.and_then(|r| {
                let t = u128::from(n) * hz * u128::from(r.den) / u128::from(r.num);
                i64::try_from(t).ok()
            })
        };
        let duration = match src.pts_order() {
            _ if frames == 0 => None,
            PtsOrder::Presentation => {
                let pts = |p: u32| {
                    src.decode_idx_of(p)
                        .and_then(|d| src.entry(d))
                        .map(|e| e.pts)
                };
                match (pts(0), pts(frames - 1)) {
                    (Some(first), Some(last)) => {
                        let span = last - first;
                        let one =
                            tick(1).or_else(|| (frames > 1).then(|| span / i64::from(frames - 1)));
                        one.map(|f| span + f)
                    }
                    _ => None,
                }
            }
            PtsOrder::Decode => tick(frames),
        };
        let mean_bps = duration.filter(|&d| d > 0).and_then(|d| {
            let bps = u128::from(bytes) * 8 * hz / u128::from(d.unsigned_abs());
            u64::try_from(bps).ok()
        });
        Ok(SeqStats {
            frames,
            duration,
            mean_bps,
        })
    }
}
