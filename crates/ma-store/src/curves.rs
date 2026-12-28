//! Résultats d'une analyse par piste ([`crate::RunKind::Timing`], [`crate::RunKind::Buffers`]) :
//! courbes, tronçons, épisodes et règles.
//!
//! Tables (`WITHOUT ROWID`, `run, track` en tête de clé) :
//! - `curves(curve, level, block, data)` : blocs de [`BLOCK_SLICES`] tranches de l'axe, à trois
//!   finesses ([`WIDTHS`]) : 100 ms, 1,6 s et 25,6 s. Une tranche garde le minimum, le maximum et la
//!   première image ; un pic d'une seule image reste donc visible à toute échelle. Un bloc sans valeur
//!   n'est pas écrit : la taille suit le nombre d'images, pas la longueur de l'axe ;
//! - `curve_info` : chiffres clés de chaque courbe, ou la raison de son absence ;
//! - `curve_segments` : tronçons de l'axe ;
//! - `timing_info` : cadence de référence et piste audio ;
//! - `episodes` : défauts groupés, avec le message de chacun ;
//! - `curve_checkpoints` : états d'une simulation de buffers, d'où la reprendre au milieu du fichier ;
//! - `rule_results` : règles qui ont jugé ou relevé quelque chose ; `rule_unjudged` : images qu'une
//!   règle n'a pas jugées, par cause. Une règle absente des deux était sans objet.
//!
//! Règles, causes et raisons sont des codes, jamais du texte à montrer.
//!
//! Un bloc (`data`) est la suite de ses tranches non vides, en entiers de longueur variable :
//! tranches vides sautées et points tous jugés ou non, minimum et première image en écart avec la tranche
//! d'avant, étendue, plus grande marche. Ces deux drapeaux et la marche servent aux chiffres clés d'une
//! partie de l'axe ([`crate::Store::curve_scan`]).

use ma_core::{AxisTime, Episode, Severity};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use crate::report::{severity_code, severity_of};
use crate::runs::RunId;
use crate::tr::{group_of, group_start};

/// Tranches d'un bloc.
const BLOCK_SLICES: i64 = 256;
/// Largeurs d'une tranche, en ticks de 27 MHz : 100 ms, puis 16 fois plus à chaque niveau.
const WIDTHS: [i64; 3] = [2_700_000, 2_700_000 * 16, 2_700_000 * 256];
/// Points de [`crate::Store::curve`] au plus : un par pixel d'un écran 4K.
pub const MAX_CURVE_POINTS: u32 = 4_096;
/// Lignes par lot : un bloc fait 7 Kio au pire.
pub(crate) const CURVE_BATCH_ROWS: usize = 1_024;

/// État le plus gros qu'un point de reprise garde. Un buffer qui déborde en décrit bien plus (117 Kio
/// mesurés) qu'un buffer sain (moins de 20 Kio), et c'est lui que l'on voudra voir de près.
pub const MAX_CHECKPOINT_BYTES: usize = 512 << 10;

/// Courbe d'une vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CurveId {
    /// Marge avant décodage.
    Margin,
    /// Écart à la cadence.
    Cadence,
    /// Écart audio/vidéo.
    Av,
    Tb,
    Mb,
    Eb,
    Cpb {
        vcl: bool,
        index: u8,
    },
    Dpb,
    Vbv,
    CpbEstimated,
}

impl CurveId {
    fn code(self) -> i64 {
        match self {
            CurveId::Margin => 0,
            CurveId::Cadence => 1,
            CurveId::Av => 2,
            CurveId::Tb => 3,
            CurveId::Mb => 4,
            CurveId::Eb => 5,
            CurveId::Dpb => 6,
            CurveId::Vbv => 7,
            CurveId::CpbEstimated => 8,
            CurveId::Cpb { vcl, index } => 256 * (1 + i64::from(vcl)) + i64::from(index),
        }
    }

    fn of(code: i64) -> Option<CurveId> {
        Some(match code {
            0 => CurveId::Margin,
            1 => CurveId::Cadence,
            2 => CurveId::Av,
            3 => CurveId::Tb,
            4 => CurveId::Mb,
            5 => CurveId::Eb,
            6 => CurveId::Dpb,
            7 => CurveId::Vbv,
            8 => CurveId::CpbEstimated,
            256..768 => CurveId::Cpb {
                vcl: code >= 512,
                index: u8::try_from(code % 256).ok()?,
            },
            _ => return None,
        })
    }
}

/// Valeurs d'une courbe entre `t` et le point suivant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurveSlice {
    /// Début, sur l'axe ([`AxisTime`]).
    pub t: i64,
    pub min: i64,
    pub max: i64,
    /// Première image de la tranche, dans l'ordre où la courbe a été construite.
    pub first_idx: u32,
    /// Tous ses points sont jugés.
    pub judged: bool,
    /// Plus grande marche qui mène à l'un de ses points jugés, avec son signe.
    pub step: i64,
}

impl CurveSlice {
    fn empty(t: i64) -> CurveSlice {
        CurveSlice {
            t,
            min: i64::MAX,
            max: i64::MIN,
            first_idx: 0,
            judged: true,
            step: 0,
        }
    }

    /// Aucune image ici : `min`, `max` et `first_idx` ne disent rien.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.min > self.max
    }

    fn add(&mut self, s: &CurveSlice) {
        if self.is_empty() {
            self.first_idx = s.first_idx;
        }
        self.min = self.min.min(s.min);
        self.max = self.max.max(s.max);
        self.judged &= s.judged;
        if s.step.unsigned_abs() > self.step.unsigned_abs() {
            self.step = s.step;
        }
    }
}

/// Bloc d'une courbe, prêt à écrire ([`CurveBuilder`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurveBlock {
    curve: CurveId,
    level: usize,
    block: i64,
    data: Vec<u8>,
}

/// Met une courbe en blocs au fil de ses points ; la mémoire ne dépend pas de leur nombre si
/// [`CurveBuilder::take`] est appelé régulièrement.
#[derive(Debug, Clone)]
pub struct CurveBuilder {
    curve: CurveId,
    last: i64,
    open: [Open; WIDTHS.len()],
    ready: Vec<CurveBlock>,
}

/// Bloc en cours d'un niveau : tranches non vides, avec leur rang sur l'axe.
#[derive(Debug, Clone, Default)]
struct Open {
    block: i64,
    slices: Vec<(i64, CurveSlice)>,
}

impl CurveBuilder {
    #[must_use]
    pub fn new(curve: CurveId) -> CurveBuilder {
        CurveBuilder {
            curve,
            last: i64::MIN,
            open: Default::default(),
            ready: Vec::new(),
        }
    }

    /// Point suivant : instants croissants (un recul est ramené à l'instant d'avant). `step` : écart avec
    /// le point jugé d'avant ; `None` : ce point n'est pas jugé.
    pub fn push(&mut self, t: AxisTime, value: i64, step: Option<i64>, idx: u32) {
        self.last = self.last.max(t.0);
        let point = CurveSlice {
            t: 0,
            min: value,
            max: value,
            first_idx: idx,
            judged: step.is_some(),
            step: step.unwrap_or(0),
        };
        for (level, (width, open)) in WIDTHS.iter().zip(&mut self.open).enumerate() {
            let slice = self.last.div_euclid(*width);
            let block = slice.div_euclid(BLOCK_SLICES);
            if open.block != block {
                self.ready.extend(open.close(self.curve, level));
                open.block = block;
            }
            if open.slices.last().is_none_or(|s| s.0 != slice) {
                open.slices.push((slice, CurveSlice::empty(0)));
            }
            if let Some((_, s)) = open.slices.last_mut() {
                s.add(&point);
            }
        }
    }

    /// Blocs finis depuis le dernier appel.
    pub fn take(&mut self) -> Vec<CurveBlock> {
        std::mem::take(&mut self.ready)
    }

    /// Derniers blocs, les inachevés compris.
    #[must_use]
    pub fn finish(mut self) -> Vec<CurveBlock> {
        for (level, open) in self.open.iter_mut().enumerate() {
            self.ready.extend(open.close(self.curve, level));
        }
        self.ready
    }
}

impl Open {
    fn close(&mut self, curve: CurveId, level: usize) -> Option<CurveBlock> {
        let slices = std::mem::take(&mut self.slices);
        (!slices.is_empty()).then(|| CurveBlock {
            curve,
            level,
            block: self.block,
            data: encode(self.block, &slices),
        })
    }
}

fn put(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v.to_le_bytes()[0] | 0x80);
        v >>= 7;
    }
    out.push(v.to_le_bytes()[0]);
}

fn get(data: &mut &[u8]) -> Option<u64> {
    let mut v = 0;
    for shift in (0..64).step_by(7) {
        let (&b, rest) = data.split_first()?;
        *data = rest;
        v |= u64::from(b & 0x7F) << shift;
        if b < 0x80 {
            return Some(v);
        }
    }
    None
}

/// Écart signé, petit s'il est petit dans un sens ou dans l'autre ; modulo 2^64, donc sans perte.
fn put_gap(out: &mut Vec<u8>, now: i64, before: i64) {
    let gap = now.wrapping_sub(before);
    put(
        out,
        (gap.cast_unsigned() << 1) ^ (gap >> 63).cast_unsigned(),
    );
}

fn get_gap(data: &mut &[u8], before: i64) -> Option<i64> {
    let v = get(data)?;
    Some(before.wrapping_add((v >> 1).cast_signed() ^ -(v & 1).cast_signed()))
}

fn encode(block: i64, slices: &[(i64, CurveSlice)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(slices.len() * 9);
    let (mut next, mut min, mut idx) = (block * BLOCK_SLICES, 0, 0);
    for (slice, s) in slices {
        put(&mut out, slice.abs_diff(next) << 1 | u64::from(!s.judged));
        put_gap(&mut out, s.min, min);
        put(&mut out, s.max.wrapping_sub(s.min).cast_unsigned());
        put_gap(&mut out, s.first_idx.into(), idx);
        put_gap(&mut out, s.step, 0);
        (next, min, idx) = (slice + 1, s.min, s.first_idx.into());
    }
    out
}

/// Tranches non vides d'un bloc, de largeur `width`, avec leur rang sur l'axe ; `None` : bloc illisible.
fn decode(block: i64, width: i64, mut data: &[u8]) -> Option<Vec<(i64, CurveSlice)>> {
    let first = block.checked_mul(BLOCK_SLICES)?;
    let end = first.checked_add(BLOCK_SLICES)?;
    let mut out = Vec::new();
    let (mut next, mut min, mut idx) = (first, 0, 0);
    while !data.is_empty() {
        let head = get(&mut data)?;
        let slice = next.checked_add_unsigned(head >> 1)?;
        if slice >= end {
            return None;
        }
        min = get_gap(&mut data, min)?;
        let max = min.wrapping_add(get(&mut data)?.cast_signed());
        idx = get_gap(&mut data, idx)?;
        let s = CurveSlice {
            t: slice.saturating_mul(width),
            min,
            max,
            first_idx: u32::try_from(idx).ok()?,
            judged: head & 1 == 0,
            step: get_gap(&mut data, 0)?,
        };
        out.push((slice, s));
        next = slice + 1;
    }
    Some(out)
}

/// Tronçon de l'axe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurveSegmentRow {
    pub segment: u32,
    pub start: AxisTime,
    pub end: AxisTime,
    /// Code de ce qui l'ouvre.
    pub cause: String,
    /// Première image, en ordre de décodage.
    pub first_idx: u32,
    /// Cadence de référence du tronçon, comme [`TimingInfoRow::cadence`] ; `None` : sans objet, ou
    /// inconnue.
    pub cadence: Option<(u64, u64, String)>,
}

/// Chiffres clés d'une courbe, dans l'unité de ses valeurs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveStats {
    pub min: i64,
    pub max: i64,
    /// `None` : pas de pente à donner.
    pub slope_ms_per_hour: Option<f64>,
    pub max_step: i64,
    /// La pente et la marche laissent de côté des points qui ne se jugent pas.
    pub partial: bool,
}

/// Taille du buffer d'une courbe, dans l'unité de ses valeurs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurveLimit {
    /// Plus petite et plus grande tailles : elles diffèrent si le flux en change.
    pub least: i64,
    pub most: i64,
    /// Buffer estimé.
    pub assumed: Option<CurveAssumptions>,
}

/// Hypothèses d'un buffer estimé, au début du flux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurveAssumptions {
    /// Débit d'entrée, en bits par seconde, et taille, en bits.
    pub rate: u64,
    pub size: u64,
    /// Tirés du flux ; sinon, valeurs par défaut du niveau.
    pub declared: bool,
    /// Attente avant le premier retrait, en ticks de 27 MHz.
    pub start_delay: i64,
    /// Elles changent plus loin.
    pub varies: bool,
}

/// Ce qu'une analyse dit d'une courbe.
#[derive(Debug, Clone, PartialEq)]
pub struct CurveInfoRow {
    pub curve: CurveId,
    /// `Err` : code de la raison de son absence.
    pub stats: Result<CurveStats, String>,
    /// `None` : pas de buffer.
    pub limit: Option<CurveLimit>,
    /// Épisodes d'un test de CPB, dont plusieurs partagent les mêmes règles ; 0 ailleurs.
    pub faults: u64,
}

/// Références d'une analyse de timing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimingInfoRow {
    /// Piste audio comparée ; `None` : aucune.
    pub audio: Option<u32>,
    /// Cadence de référence, en images par seconde (numérateur, dénominateur), et code de son
    /// origine : celle du plus long tronçon qui en a une. Chaque tronçon a la sienne
    /// ([`CurveSegmentRow::cadence`]). `None` : sans objet.
    pub cadence: Option<(u64, u64, String)>,
    /// Écart de la moyenne à la cadence reconnue.
    pub ppm: Option<i32>,
    /// Instant du premier point d'accès, quand il vient trop tard pour un bord normal de capture.
    pub first_access: Option<AxisTime>,
    /// Aucune image n'est un point d'accès.
    pub no_access: bool,
}

/// Bilan d'une règle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleResultRow {
    pub rule: String,
    /// Elle a jugé au moins une image.
    pub judged: bool,
    /// Tous ses épisodes, ceux qui ne sont pas gardés compris.
    pub episodes: u64,
}

/// Images qu'une règle n'a pas jugées, pour une cause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleUnjudgedRow {
    pub rule: String,
    /// Code de la cause.
    pub why: String,
    /// Bord normal d'une capture : n'empêche pas « conforme » à lui seul.
    pub edge: bool,
    /// Elle a jugé d'autres images.
    pub partial: bool,
    pub count: u64,
}

/// Point de reprise d'une simulation, au début de l'image `decode_idx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurveCheckpoint {
    pub t: AxisTime,
    pub decode_idx: u32,
    /// TS : premier paquet que la reprise doit donner aux modèles. 0 ailleurs.
    pub packet: u64,
    /// Au plus [`MAX_CHECKPOINT_BYTES`] : plus gros, il n'est pas écrit, et le précédent sert.
    pub state: Vec<u8>,
}

/// Résultats d'une piste, à écrire ([`crate::Store::put_curves`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CurveBatch {
    pub track: u32,
    pub blocks: Vec<CurveBlock>,
    pub segments: Vec<CurveSegmentRow>,
    pub infos: Vec<CurveInfoRow>,
    pub timing: Option<TimingInfoRow>,
    pub rules: Vec<RuleResultRow>,
    pub unjudged: Vec<RuleUnjudgedRow>,
    pub checkpoints: Vec<CurveCheckpoint>,
}

impl CurveBatch {
    /// Découpe en lots de [`CURVE_BATCH_ROWS`] blocs et tronçons au plus ; le reste, petit, part avec
    /// le dernier.
    pub(crate) fn split(mut self) -> Vec<CurveBatch> {
        let mut out = Vec::new();
        while self.blocks.len() + self.segments.len() > CURVE_BATCH_ROWS {
            let n = self.blocks.len().min(CURVE_BATCH_ROWS);
            let m = self.segments.len().min(CURVE_BATCH_ROWS - n);
            out.push(CurveBatch {
                track: self.track,
                blocks: self.blocks.drain(..n).collect(),
                segments: self.segments.drain(..m).collect(),
                ..CurveBatch::default()
            });
        }
        out.push(self);
        out
    }
}

/// Épisode d'une piste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeRow {
    /// Rang, par ordre d'ouverture.
    pub seq: u32,
    /// Identifiant du message ; la piste de solution est `<rule>-hint`.
    pub rule: String,
    pub severity: Severity,
    pub segment: u32,
    pub first_idx: u32,
    pub last_idx: u32,
    pub start: AxisTime,
    pub end: AxisTime,
    pub worst: i64,
    pub worst_idx: u32,
    pub count: u64,
    /// `seq` de son message ; `None` : en sourdine.
    pub message: Option<u64>,
}

/// Épisode à écrire ; part dans le lot du message qu'il cite ([`crate::StoreSink::push_episode`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct NewEpisode {
    pub track: u32,
    pub seq: u32,
    pub episode: Episode,
}

pub(crate) fn insert_episodes(
    tx: &Transaction<'_>,
    run: RunId,
    rows: &[(usize, NewEpisode)],
    seqs: &[Option<u64>],
) -> rusqlite::Result<u64> {
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO episodes(run, track, seq, rule, severity, segment, first_idx,
             last_idx, start, end, worst, worst_idx, count, message)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
    )?;
    for (message, r) in rows {
        let e = &r.episode;
        st.execute(params![
            run,
            r.track,
            r.seq,
            e.rule.def.id,
            severity_code(e.rule.severity),
            e.segment,
            e.first_idx,
            e.last_idx,
            e.start.0,
            e.end.0,
            e.worst,
            e.worst_idx,
            e.count,
            seqs.get(*message).copied().flatten(),
        ])?;
    }
    Ok(rows.len() as u64)
}

/// Points de reprise d'un lot ; rend leur nombre, les trop gros laissés de côté.
fn insert_checkpoints(tx: &Transaction<'_>, run: RunId, b: &CurveBatch) -> rusqlite::Result<usize> {
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO curve_checkpoints(run, track, t, decode_idx, packet, state)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    let kept = |p: &&CurveCheckpoint| p.state.len() <= MAX_CHECKPOINT_BYTES;
    let mut points = 0;
    for r in b.checkpoints.iter().filter(kept) {
        let packet = r.packet.cast_signed();
        st.execute(params![run, b.track, r.t.0, r.decode_idx, packet, r.state])?;
        points += 1;
    }
    Ok(points)
}

fn insert_infos(tx: &Transaction<'_>, run: RunId, b: &CurveBatch) -> rusqlite::Result<()> {
    let track = b.track;
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO curve_info(run, track, curve, reason, min, max, slope, max_step,
             partial, least, most, rate, size, declared, start_delay, varies,
             faults)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
    )?;
    for r in &b.infos {
        let s = r.stats.as_ref().ok();
        let assumed = r.limit.and_then(|l| l.assumed);
        st.execute(params![
            run,
            track,
            r.curve.code(),
            r.stats.as_ref().err(),
            s.map(|s| s.min),
            s.map(|s| s.max),
            s.and_then(|s| s.slope_ms_per_hour),
            s.map(|s| s.max_step),
            s.is_some_and(|s| s.partial),
            r.limit.map(|l| l.least),
            r.limit.map(|l| l.most),
            assumed.map(|a| a.rate.cast_signed()),
            assumed.map(|a| a.size.cast_signed()),
            assumed.map(|a| a.declared),
            assumed.map(|a| a.start_delay),
            assumed.map(|a| a.varies),
            r.faults,
        ])?;
    }
    Ok(())
}

/// Écrit un lot (fil écrivain) ; rend le nombre de lignes. Une ligne de même clé est remplacée.
pub(crate) fn insert(tx: &Transaction<'_>, run: RunId, b: &CurveBatch) -> rusqlite::Result<u64> {
    let track = b.track;
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO curves(run, track, curve, level, block, data)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    for r in &b.blocks {
        st.execute(params![
            run,
            track,
            r.curve.code(),
            r.level,
            r.block,
            r.data
        ])?;
    }
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO curve_segments(run, track, seg, start, end, cause, first_idx,
             rate_num, rate_den, source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    for r in &b.segments {
        st.execute(params![
            run,
            track,
            r.segment,
            r.start.0,
            r.end.0,
            r.cause,
            r.first_idx,
            r.cadence.as_ref().map(|c| c.0),
            r.cadence.as_ref().map(|c| c.1),
            r.cadence.as_ref().map(|c| &c.2)
        ])?;
    }
    insert_infos(tx, run, b)?;
    if let Some(t) = &b.timing {
        let (num, den, source) = t.cadence.as_ref().map_or((None, None, None), |c| {
            // Le moteur ne donne que des cadences réduites, bien en deçà de la borne.
            let int = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
            (Some(int(c.0)), Some(int(c.1)), Some(&c.2))
        });
        tx.prepare_cached(
            "INSERT OR REPLACE INTO timing_info(run, track, audio, rate_num, rate_den, source, ppm,
             first_access, no_access) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?
        .execute(params![
            run,
            track,
            t.audio,
            num,
            den,
            source,
            t.ppm,
            t.first_access.map(|a| a.0),
            t.no_access
        ])?;
    }
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO rule_results(run, track, rule, judged, episodes)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for r in &b.rules {
        st.execute(params![run, track, r.rule, r.judged, r.episodes])?;
    }
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO rule_unjudged(run, track, rule, why, edge, partial, count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for r in &b.unjudged {
        st.execute(params![
            run, track, r.rule, r.why, r.edge, r.partial, r.count
        ])?;
    }
    let points = insert_checkpoints(tx, run, b)?;
    let small =
        points + b.infos.len() + b.rules.len() + b.unjudged.len() + usize::from(b.timing.is_some());
    Ok((b.blocks.len() + b.segments.len() + small) as u64)
}

/// Finesse d'une lecture de `points` points : la plus grande qui donne encore une tranche au moins par point.
fn level_of((from, to): (i64, i64), points: u32, live: bool) -> usize {
    let points = u128::from(points.clamp(1, MAX_CURVE_POINTS));
    WIDTHS
        .iter()
        .take(if live { 1 } else { WIDTHS.len() })
        .rposition(|w| u128::from(w.unsigned_abs()) * points <= to.abs_diff(from).into())
        .unwrap_or(0)
}

/// Fin du dernier point que rend [`crate::Store::curve`] pour la même demande : `to` ou un peu après, au bout de
/// sa tranche.
#[must_use]
pub fn curve_points_end((from, to): (AxisTime, AxisTime), points: u32) -> AxisTime {
    let width = WIDTHS[level_of((from.0, to.0), points, false)];
    let last = to.0.saturating_sub(1).div_euclid(width);
    AxisTime(last.saturating_add(1).saturating_mul(width))
}

/// Voir [`crate::Store::curve`].
pub(crate) fn curve(
    c: &Connection,
    run: RunId,
    track: u32,
    id: CurveId,
    window: (i64, i64),
    points: u32,
    live: bool,
) -> rusqlite::Result<Vec<CurveSlice>> {
    let (from, to) = window;
    if from >= to {
        return Ok(Vec::new());
    }
    let level = level_of(window, points, live);
    let points = u64::from(points.clamp(1, MAX_CURVE_POINTS));
    let width = WIDTHS[level];
    let (first, last) = (from.div_euclid(width), (to - 1).div_euclid(width));
    let count = last.abs_diff(first) + 1;
    let points = points.min(count);
    let mut out: Vec<CurveSlice> = Vec::new();
    slices(
        c,
        (run, track, id),
        level,
        (first, last),
        &mut |slice, s| {
            if out.is_empty() {
                let at = |i| {
                    let slice = first.saturating_add_unsigned(group_start(i, count, points));
                    CurveSlice::empty(slice.saturating_mul(width))
                };
                out = (0..points).map(at).collect();
            }
            if let Some(p) = out.get_mut(group_of(slice.abs_diff(first), count, points)) {
                p.add(s);
            }
        },
    )?;
    Ok(out)
}

/// Voir [`crate::Store::curve_end`].
pub(crate) fn end(
    c: &Connection,
    run: RunId,
    track: u32,
    id: CurveId,
) -> rusqlite::Result<Option<i64>> {
    let last: Option<i64> = c
        .prepare_cached(
            "SELECT MAX(block) FROM curves WHERE run = ?1 AND track = ?2 AND curve = ?3 AND level = 0",
        )?
        .query_row(params![run, track, id.code()], |r| r.get(0))?;
    let end = |b: i64| b.saturating_add(1).saturating_mul(BLOCK_SLICES * WIDTHS[0]);
    Ok(last.map(end))
}

/// Voir [`crate::Store::curve_scan`].
pub(crate) fn scan(
    c: &Connection,
    of: (RunId, u32, CurveId),
    (from, to): (i64, i64),
    each: &mut dyn FnMut(&CurveSlice),
) -> rusqlite::Result<()> {
    if from >= to {
        return Ok(());
    }
    let span = (from.div_euclid(WIDTHS[0]), (to - 1).div_euclid(WIDTHS[0]));
    slices(c, of, 0, span, &mut |_, s| each(s))
}

/// Tranches non vides de rang `first` à `last` d'un niveau, dans l'ordre.
fn slices(
    c: &Connection,
    (run, track, id): (RunId, u32, CurveId),
    level: usize,
    (first, last): (i64, i64),
    each: &mut dyn FnMut(i64, &CurveSlice),
) -> rusqlite::Result<()> {
    let mut st = c.prepare_cached(
        "SELECT block, data FROM curves
         WHERE run = ?1 AND track = ?2 AND curve = ?3 AND level = ?4 AND block BETWEEN ?5 AND ?6
         ORDER BY block",
    )?;
    let mut rows = st.query(params![
        run,
        track,
        id.code(),
        level,
        first.div_euclid(BLOCK_SLICES),
        last.div_euclid(BLOCK_SLICES)
    ])?;
    while let Some(r) = rows.next()? {
        let block =
            decode(r.get(0)?, WIDTHS[level], r.get_ref(1)?.as_blob()?).ok_or_else(|| {
                rusqlite::Error::FromSqlConversionFailure(
                    1,
                    rusqlite::types::Type::Blob,
                    "bloc de courbe illisible".into(),
                )
            })?;
        for (slice, s) in &block {
            if (first..=last).contains(slice) {
                each(*slice, s);
            }
        }
    }
    Ok(())
}

pub(crate) fn infos(c: &Connection, run: RunId, track: u32) -> rusqlite::Result<Vec<CurveInfoRow>> {
    c.prepare_cached(
        "SELECT curve, reason, min, max, slope, max_step, partial, least, most, rate, size, declared,
             start_delay, varies, faults FROM curve_info
         WHERE run = ?1 AND track = ?2 ORDER BY curve",
    )?
    .query_map([run, track], |r| {
        let code = r.get(0)?;
        let reason: Option<String> = r.get(1)?;
        Ok(CurveInfoRow {
            curve: CurveId::of(code).ok_or(rusqlite::Error::IntegralValueOutOfRange(0, code))?,
            stats: match reason {
                Some(reason) => Err(reason),
                None => Ok(CurveStats {
                    min: r.get(2)?,
                    max: r.get(3)?,
                    slope_ms_per_hour: r.get(4)?,
                    max_step: r.get(5)?,
                    partial: r.get(6)?,
                }),
            },
            limit: limit_at(r)?,
            faults: r.get(14)?,
        })
    })?
    .collect()
}

fn limit_at(r: &Row<'_>) -> rusqlite::Result<Option<CurveLimit>> {
    let (Some(least), Some(most)) = (r.get(7)?, r.get(8)?) else {
        return Ok(None);
    };
    let assumed = match r.get::<_, Option<i64>>(9)? {
        None => None,
        Some(rate) => Some(CurveAssumptions {
            rate: rate.cast_unsigned(),
            size: r.get::<_, i64>(10)?.cast_unsigned(),
            declared: r.get(11)?,
            start_delay: r.get(12)?,
            varies: r.get(13)?,
        }),
    };
    Ok(Some(CurveLimit {
        least,
        most,
        assumed,
    }))
}

/// Voir [`crate::Store::curve_ids`].
pub(crate) fn ids(c: &Connection, run: RunId, track: u32) -> rusqlite::Result<Vec<CurveId>> {
    let mut st = c.prepare_cached(
        "SELECT MIN(curve) FROM curves WHERE run = ?1 AND track = ?2 AND curve > ?3",
    )?;
    let mut out = Vec::new();
    let mut after = -1;
    // Une recherche par courbe, jamais un parcours de leurs blocs.
    while let Some(code) =
        st.query_row(params![run, track, after], |r| r.get::<_, Option<i64>>(0))?
    {
        out.extend(CurveId::of(code));
        after = code;
    }
    Ok(out)
}

pub(crate) fn segments(
    c: &Connection,
    run: RunId,
    track: u32,
) -> rusqlite::Result<Vec<CurveSegmentRow>> {
    c.prepare_cached(
        "SELECT seg, start, end, cause, first_idx, rate_num, rate_den, source
         FROM curve_segments
         WHERE run = ?1 AND track = ?2 ORDER BY seg",
    )?
    .query_map([run, track], |r| {
        Ok(CurveSegmentRow {
            segment: r.get(0)?,
            start: AxisTime(r.get(1)?),
            end: AxisTime(r.get(2)?),
            cause: r.get(3)?,
            first_idx: r.get(4)?,
            cadence: cadence_at(r, 5)?,
        })
    })?
    .collect()
}

/// Cadence rangée dans trois colonnes à partir de `at` : numérateur, dénominateur, origine.
fn cadence_at(r: &Row<'_>, at: usize) -> rusqlite::Result<Option<(u64, u64, String)>> {
    let source: Option<String> = r.get(at + 2)?;
    source
        .map(|source| Ok((r.get(at)?, r.get(at + 1)?, source)))
        .transpose()
}

pub(crate) fn timing(
    c: &Connection,
    run: RunId,
    track: u32,
) -> rusqlite::Result<Option<TimingInfoRow>> {
    c.prepare_cached(
        "SELECT audio, rate_num, rate_den, source, ppm, first_access, no_access
         FROM timing_info WHERE run = ?1 AND track = ?2",
    )?
    .query_row([run, track], |r| {
        Ok(TimingInfoRow {
            audio: r.get(0)?,
            cadence: cadence_at(r, 1)?,
            ppm: r.get(4)?,
            first_access: r.get::<_, Option<i64>>(5)?.map(AxisTime),
            no_access: r.get(6)?,
        })
    })
    .optional()
}

/// Voir [`crate::Store::curve_checkpoint`].
pub(crate) fn checkpoint(
    c: &Connection,
    run: RunId,
    track: u32,
    at: i64,
) -> rusqlite::Result<Option<CurveCheckpoint>> {
    c.prepare_cached(
        "SELECT t, decode_idx, packet, state FROM curve_checkpoints
         WHERE run = ?1 AND track = ?2 AND t <= ?3 ORDER BY t DESC LIMIT 1",
    )?
    .query_row(params![run, track, at], |r| {
        Ok(CurveCheckpoint {
            t: AxisTime(r.get(0)?),
            decode_idx: r.get(1)?,
            packet: r.get::<_, i64>(2)?.cast_unsigned(),
            state: r.get(3)?,
        })
    })
    .optional()
}

pub(crate) fn episodes(
    c: &Connection,
    run: RunId,
    track: u32,
) -> rusqlite::Result<Vec<EpisodeRow>> {
    c.prepare_cached(
        "SELECT seq, rule, severity, segment, first_idx, last_idx, start, end, worst, worst_idx,
             count, message
         FROM episodes WHERE run = ?1 AND track = ?2 ORDER BY seq",
    )?
    .query_map([run, track], |r| {
        let severity = r.get(2)?;
        Ok(EpisodeRow {
            seq: r.get(0)?,
            rule: r.get(1)?,
            severity: severity_of(severity)
                .ok_or(rusqlite::Error::IntegralValueOutOfRange(2, severity))?,
            segment: r.get(3)?,
            first_idx: r.get(4)?,
            last_idx: r.get(5)?,
            start: AxisTime(r.get(6)?),
            end: AxisTime(r.get(7)?),
            worst: r.get(8)?,
            worst_idx: r.get(9)?,
            count: r.get(10)?,
            message: r.get(11)?,
        })
    })?
    .collect()
}

pub(crate) fn rules(
    c: &Connection,
    run: RunId,
    track: u32,
) -> rusqlite::Result<(Vec<RuleResultRow>, Vec<RuleUnjudgedRow>)> {
    let results = c
        .prepare_cached(
            "SELECT rule, judged, episodes FROM rule_results
             WHERE run = ?1 AND track = ?2 ORDER BY rule",
        )?
        .query_map([run, track], |r| {
            Ok(RuleResultRow {
                rule: r.get(0)?,
                judged: r.get(1)?,
                episodes: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let unjudged = c
        .prepare_cached(
            "SELECT rule, why, edge, partial, count FROM rule_unjudged
             WHERE run = ?1 AND track = ?2 ORDER BY rule, why",
        )?
        .query_map([run, track], |r| {
            Ok(RuleUnjudgedRow {
                rule: r.get(0)?,
                why: r.get(1)?,
                edge: r.get(2)?,
                partial: r.get(3)?,
                count: r.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok((results, unjudged))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_codes_roundtrip() {
        let mut seen = std::collections::BTreeSet::new();
        for id in [
            CurveId::Margin,
            CurveId::Cadence,
            CurveId::Av,
            CurveId::Tb,
            CurveId::Mb,
            CurveId::Eb,
            CurveId::Dpb,
            CurveId::Vbv,
            CurveId::CpbEstimated,
            CurveId::Cpb {
                vcl: false,
                index: 0,
            },
            CurveId::Cpb {
                vcl: false,
                index: 255,
            },
            CurveId::Cpb {
                vcl: true,
                index: 0,
            },
            CurveId::Cpb {
                vcl: true,
                index: 255,
            },
        ] {
            assert_eq!(CurveId::of(id.code()), Some(id));
            assert!(seen.insert(id.code()));
        }
        assert_eq!(CurveId::of(768), None);
    }

    /// Valeurs extrêmes et tranches vides : rendues sans perte.
    #[test]
    fn blocks_roundtrip() {
        for block in [0, -3, 1 << 40] {
            let first = block * BLOCK_SLICES;
            let slice = |k: i64, min, max, first_idx, step| {
                let s = CurveSlice {
                    t: (first + k).saturating_mul(100),
                    min,
                    max,
                    first_idx,
                    judged: step != 1,
                    step,
                };
                (first + k, s)
            };
            let slices = [
                slice(0, i64::MIN, i64::MAX, 7, 0),
                slice(1, i64::MAX, i64::MAX, 0, i64::MIN),
                slice(200, -1, 1, u32::MAX, i64::MAX),
                slice(255, 0, 0, 3, 1),
            ];
            let data = encode(block, &slices);
            assert_eq!(decode(block, 100, &data).unwrap(), slices);
            // Tronqué ou décalé : refusé, sans panique.
            assert_eq!(decode(block, 100, &data[..data.len() - 1]), None);
            assert_eq!(decode(block, 100, &[0xFF; 40]), None);
        }
        assert_eq!(decode(i64::MAX, 100, &[0]), None);
    }
}
