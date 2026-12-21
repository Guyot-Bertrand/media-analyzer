//! Contrôles du PCR : répétition (2.3a), discontinuité (2.3b) et précision (2.4), avec la
//! mesure informative du débit moyen d'une minute.
//!
//! **PID suivis** : les PID de PCR des PMT gardées ([`Programs::is_pcr_pid`]). Un PCR est lu
//! dans le champ d'adaptation de tout paquet analysé du PID ; sa valeur (33 bits de base et
//! extension, modulo 2³³ × 300) est déroulée : l'écart à la valeur précédente est pris au
//! bouclage près, dans ]−cycle/2, cycle/2].
//!
//! - **2.3a** : compteur d'arrivée par PID (échéances de [`Deadlines`]), parti de la PMT qui
//!   déclare le PID de PCR puis de chaque PCR ; un PID sans aucun PCR depuis sa PMT donne
//!   `tr-pcr-absent` (rien à mesurer, l'occurrence sort à l'échéance). Une
//!   occurrence par trou (D6), `since_packet` = paquet du PCR précédent, au premier créneau dont
//!   l'arrivée dépasse l'échéance. Cause : le premier 1.4 du PID dans [PCR précédent, paquet de
//!   l'occurrence] (C18). Entre deux PCR de référence, l'arrivée est extrapolée : l'échéance
//!   franchie n'est qu'une **candidate**, confirmée au PCR suivant du PID si l'intervalle mesuré
//!   dépasse le seuil — ΔPCR quand l'intervalle est valide (sans indicateur, 0 < ΔPCR ≤ 100 ms,
//!   octets croissants : le temps des PCR, ISO/IEC 13818-1 §2.4.2.2), sinon l'écart des arrivées
//!   — et oubliée sinon. Un intervalle trop long sans candidate (extrapolation en retard, ou PCR
//!   précédent arrivé avant la base de temps) donne l'occurrence à ce PCR, s'il a une arrivée.
//!   Sur un intervalle invalide (indicateur, saut, recul, plus de 100 ms), la mesure est la
//!   durée de ses octets au débit médian des derniers intervalles valides du PID (un trou réel
//!   est compté ; un saut de PCR, dont les octets ne durent pas, ne l'est pas), à défaut l'écart
//!   d'arrivée ; en VBR, ce n'est qu'une approximation. Une candidate est confirmée sans
//!   attendre le PCR suivant : pour le PID de référence, dès que l'arrivée dépasse celle de son
//!   franchissement de [`CONFIRM_MARGIN_TICKS`] ; pour un autre PID, dès que **deux preuves** le
//!   donnent ensemble : le temps des PCR de référence a dépassé de plus du seuil celui du PCR de
//!   référence qui suit son PCR, et l'arrivée dépasse celle de son franchissement de la même
//!   marge (chacune couvre le défaut de l'autre : arrivée en avance sur une rafale, PCR de
//!   référence de valeur fausse). Au retrait du PID ou à la fin du flux, elle n'est confirmée
//!   que si les octets reçus depuis son dernier PCR durent plus que le seuil au débit médian du
//!   PID (le débit moyen sous trois intervalles valides). L'occurrence sort donc après sa
//!   position, à sa position d'origine. Une seule occurrence par trou.
//! - **2.3b** : ΔPCR hors de [0, `pcr_discontinuity`] sans `discontinuity_indicator` ; occurrence
//!   au second PCR, `delta_ms` signé. Le PCR qui suit un indicateur (dans son paquet ou dans un
//!   paquet du PID depuis le PCR précédent) n'est pas comparé. 2.3b compare des valeurs : il est
//!   évalué sans horloge d'arrivée dès deux PCR (C14).
//! - **2.4** : le PCR k est jugé quand ses [`ACCURACY_HALF_WINDOW`] successeurs sont vus, ou à
//!   la fin. Sa fenêtre est celle des PCR k − 8 à k + 8 reliés à k par des intervalles valides
//!   (sans `discontinuity_indicator`, 0 < ΔPCR ≤ 100 ms, Δoctets > 0) : elle s'arrête, de chaque
//!   côté, au premier intervalle invalide (C5). Il faut [`ACCURACY_MIN_INTERVALS`] intervalles
//!   non adjacents à k, et un débit local constant ((max − min) / médiane des débits de ces
//!   intervalles ≤ [`VBR_TOLERANCE_PPM`]). L'écart est `PCR_k` moins la droite des moindres carrés
//!   (PCR en fonction de l'offset) des autres PCR de la fenêtre. Erreur si |écart| >
//!   `pcr_accuracy_ns`. État : « avertissement » s'il y a une occurrence, sinon « correct » si au
//!   moins 90 % des PCR jugés ont été évalués, sinon « non évaluable » avec
//!   `tr-pcr-accuracy-vbr`, une fois par PID, à la fin. Cause de 2.3b et 2.4 : le premier 1.4 du
//!   PID dans [PCR précédent, PCR courant].
//! - **Mesure informative** : droite des moindres carrés (PCR en fonction de l'offset) sur la
//!   dernière minute (`mean_rate_window`), PCR retenus à un par
//!   [`MEAN_RATE_DECIMATION_TICKS`] au plus. Sa pente donne le débit moyen ; l'écart de chaque PCR
//!   à cette droite est agrégé par tranche de 100 ms d'arrivée ([`PcrInfoRow`]). Ces écarts ne
//!   sont jamais comptés en 2.4. La droite repart d'un PCR qui porte (ou suit) un
//!   `discontinuity_indicator`, qui recule, dont l'offset n'avance pas, ou qui saute : si les
//!   deux PCR ont une arrivée, |ΔPCR − Δarrivée| > `pcr_discontinuity` ; sinon ΔPCR >
//!   [`MEAN_RESTART_TICKS`] (1 s). Des PCR espacés mais réguliers (150 ms, 500 ms : défauts 2.3a,
//!   voire 2.3b) ne l'interrompent donc pas. Au redémarrage, le débit moyen
//!   de l'état 2.4 est effacé (pas de valeur périmée) jusqu'à ce que la nouvelle droite ait deux
//!   PCR. La fenêtre est découpée en
//!   [`MEAN_BUCKETS`] paniers de `mean_rate_window` / 60 (10 s au plus : une fenêtre de plus
//!   de 10 min, [`crate::MAX_MEAN_RATE_WINDOW`], vaut 10 min) ; elle couvre donc les 59 derniers
//!   paniers complets et le panier en cours.
//!
//! **Sans base de temps** : 2.3a et 2.4 sont « non évaluables » ; un PID de PCR sans aucun PCR
//! l'est pour les trois indicateurs (avec une base de temps, 2.3a y donne `tr-pcr-absent`). Si aucun PID de PCR n'a été déclaré, une ligne sans PID
//! « non évaluable » est donnée à la fin pour chacun.
//!
//! **Coût et mémoire bornés** : par PID suivi, une fenêtre de 17 PCR (jugement en O(17)) et la
//! droite de la minute tenue par sommes exactes (entiers de 128 bits) en
//! [`MEAN_BUCKETS`] paniers glissants : un PCR coûte O(1), quel que soit l'historique, au plus
//! O([`MEAN_BUCKETS`]) quand l'origine des coordonnées est déplacée (rare) ou quand le PID
//! cesse d'être un PID de PCR. L'état lourd d'un PID est libéré quand il n'est plus PID de PCR ;
//! l'état léger est un tableau de 8 192.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ma_core::{Cause, Indicator, IndicatorState, Message, Param};
use ma_store::{PcrInfoRow, SLICE_TICKS, TrStateRow};
use ma_ts::AdaptationField;

use crate::analyzer::{Counts, Slot, TrOutput, place};
use crate::config::TrConfig;
use crate::continuity::PIDS;
use crate::messages::{
    PCR_ABSENT, PCR_ACCURACY, PCR_ACCURACY_VBR, PCR_DISCONTINUITY, PCR_REPETITION, info, occurrence,
};
use crate::programs::Programs;
use crate::tables::{Deadlines, Key, millis, ticks};

/// 2.4 : PCR voisins de part et d'autre du PCR jugé.
pub const ACCURACY_HALF_WINDOW: usize = 8;
/// 2.4 : intervalles valides (non adjacents au PCR jugé) nécessaires.
pub const ACCURACY_MIN_INTERVALS: usize = 8;
/// 2.4 : tolérance du débit local constant, (max − min) / médiane.
pub const VBR_TOLERANCE_PPM: u32 = 1_000;
/// Mesure informative : un PCR retenu par 10 ms au plus.
pub const MEAN_RATE_DECIMATION_TICKS: i64 = 270_000;

/// Fenêtre de 2.4 : le PCR jugé et ses voisins.
const RING: usize = 2 * ACCURACY_HALF_WINDOW + 1;
/// Cycle du PCR (base sur 33 bits × 300).
const PCR_WRAP: i128 = (1 << 33) * 300;
/// Droite de la minute : saut de PCR qui la fait repartir quand l'un des deux PCR n'a pas
/// d'arrivée (pas d'horloge pour mesurer le saut) : ΔPCR > 1 s.
const MEAN_RESTART_TICKS: i64 = 27_000_000;
/// Intervalle valide : 0 < ΔPCR ≤ 100 ms.
const VALID_INTERVAL_TICKS: i64 = 2_700_000;
/// 2.3a : marge de confirmation d'une candidate **du PID de référence** sans PCR suivant. Elle
/// naît quand l'arrivée dépasse celle du PCR précédent `A_p` de 40 ms. Pour la référence, `A_p`
/// n'est jamais sous le temps des PCR `T_p`, et l'arrivée reste sous `T_p + 100 ms` tant que le
/// plafond de l'horloge n'est pas levé ; une arrivée qui dépasse le franchissement de 100 ms de
/// plus (`A_p + 140 ms`) suppose donc le plafond levé (temps d'un autre PID de PCR, ou 1 s
/// d'octets au débit médian) et prouve, sous l'hypothèse de l'horloge (aucune rafale de plus d'1 s
/// au débit médian), que plus de 40 ms réelles se sont écoulées sans PCR.
///
/// **Autre PID** : son arrivée peut retarder sur le temps réel (extrapolation au débit médian
/// d'une rafale), la règle précédente seule n'y vaut pas ; le temps des PCR de la référence seul
/// non plus (un PCR de référence de valeur fausse, mais d'intervalle valide, le fausse d'autant).
/// Sa candidate se confirme quand les **deux** preuves sont réunies :
/// - le temps des PCR de la référence : `T_next(p)`, le temps du premier PCR de référence qui
///   suit son PCR p, vaut au moins le temps réel en p quand les PCR de référence sont justes ; il
///   faut que le temps de référence courant dépasse `T_next(p) + seuil` ;
/// - l'arrivée : elle doit dépasser celle du franchissement (`A_p + seuil`) de cette marge.
///
/// Sans temps de référence, ou sans l'une des preuves, la candidate attend le PCR suivant du PID
/// ou la fin.
const CONFIRM_MARGIN_TICKS: i64 = 2_700_000;
/// 2.3a : intervalles valides gardés par PID pour son débit médian.
const RATES_OF: usize = 15;
/// 2.3a : temps de référence gardés (époques récentes) pour la confirmation d'un autre PID.
const REF_TIMES: usize = 64;

/// Candidate 2.3a en attente : message, identifiant (les entrées de file périmées sont ignorées),
/// `since_packet`, arrivée à dépasser pour la confirmer sans attendre le PCR suivant (celle de
/// son franchissement plus [`CONFIRM_MARGIN_TICKS`]).
#[derive(Debug)]
struct Pending {
    message: Message,
    id: u64,
    since: u64,
    arrival_proof: i64,
}

/// Intervalle 2.3a de `prev` à `slot` (ticks) : ΔPCR `d` s'il est valide ; sinon (indicateur,
/// saut, recul, plus de 100 ms) la durée de ses octets au débit médian `rates` du PID, à défaut
/// (débit inconnu) l'écart d'arrivée. Un trou réel a les octets de sa durée ; un saut de PCR, non
/// (ce n'est pas un 2.3a). Limite en VBR : la durée d'un intervalle invalide n'est qu'approchée
/// au débit médian.
fn repetition_interval(
    rates: &VecDeque<(i64, u64)>,
    prev: Slot,
    slot: Slot,
    d: i64,
    valid: bool,
) -> Option<i64> {
    if valid {
        return Some(d);
    }
    match bytes_duration(rates, slot.offset.saturating_sub(prev.offset)) {
        Some(g) => Some(g),
        None => slot.arrival.zip(prev.arrival).map(|(a1, a0)| a1 - a0),
    }
}

/// Durée (ticks) de `bytes` octets au débit médian `rates` ; `None` sans débit connu.
fn bytes_duration(rates: &VecDeque<(i64, u64)>, bytes: u64) -> Option<i64> {
    median_rate(rates).map(|(t, b)| {
        i64::try_from(i128::from(bytes) * i128::from(t) / i128::from(b.max(1))).unwrap_or(i64::MAX)
    })
}

/// Débit médian (ΔPCR, Δoctets) d'intervalles valides (médiane basse) ; sous trois intervalles,
/// leur débit moyen, comme l'horloge (une médiane basse rendrait le plus rapide des deux, un
/// éventuel aberrant) ; `None` sans intervalle.
fn median_rate(rates: &VecDeque<(i64, u64)>) -> Option<(i64, u64)> {
    let n = rates.len().min(RATES_OF);
    if (1..3).contains(&n) {
        return Some(rates.iter().take(n).fold((0, 0), |(t, b), r| {
            (t.saturating_add(r.0), b.saturating_add(r.1))
        }));
    }
    let mut v = [(0i64, 1u64); RATES_OF];
    for (slot, r) in v.iter_mut().zip(rates.iter()) {
        *slot = *r;
    }
    let v = &mut v[..n];
    v.sort_unstable_by(|a, b| {
        (i128::from(a.0) * i128::from(b.1)).cmp(&(i128::from(b.0) * i128::from(a.1)))
    });
    v.get(n.checked_sub(1)? / 2).copied()
}
/// Paniers de la droite de la minute (fenêtre / 60 chacun).
pub(crate) const MEAN_BUCKETS: usize = 60;
#[allow(clippy::cast_possible_wrap, reason = "60")]
const MEAN_BUCKETS_I64: i64 = MEAN_BUCKETS as i64;
/// Largeur maximale d'un panier : 10 s (fenêtre de 10 min au plus,
/// [`crate::MAX_MEAN_RATE_WINDOW`]). Borne le nombre de PCR retenus (6 000 par minute au plus)
/// et donc les sommes, sans dépassement sur 128 bits.
const MAX_BUCKET_TICKS: i64 = 270_000_000;
/// Écart (octets ou ticks) d'un nouveau PCR à l'origine de la droite de la minute au-delà duquel
/// l'origine est déplacée sur lui. Cela garde petites les coordonnées des PCR d'un flux régulier ;
/// ce n'est pas une borne de celles des PCR déjà retenus (un PCR peut en être loin). Les sommes
/// sont donc calculées en arithmétique vérifiée : une somme qui dépasserait 128 bits fait repartir
/// la droite de ce PCR (report de T9, m5), sans panique.
const MEAN_SPAN: i128 = 1 << 40;
/// 2.4 : PCR évalués nécessaires, en dixièmes des PCR jugés.
const EVALUATED_TENTHS: u64 = 9;

/// Écart signé de `prev` à `cur`, au bouclage près.
fn wrapped_delta(prev: u64, cur: u64) -> i64 {
    let mut d = (i128::from(cur) - i128::from(prev)).rem_euclid(PCR_WRAP);
    if d > PCR_WRAP / 2 {
        d -= PCR_WRAP;
    }
    i64::try_from(d).unwrap_or(0)
}

/// `n / d` arrondi au plus proche (moitiés loin de zéro), `d > 0`.
fn round_div(n: i128, d: i128) -> i64 {
    let q = if n >= 0 {
        (n + d / 2) / d
    } else {
        (n - d / 2) / d
    };
    i64::try_from(q).unwrap_or(if n >= 0 { i64::MAX } else { i64::MIN })
}

/// Ticks de 27 MHz (réels) en ns, arrondis.
#[allow(
    clippy::cast_possible_truncation,
    reason = "écart borné par la fenêtre, converti après arrondi"
)]
fn ticks_to_ns(t: f64) -> i64 {
    (t * 1_000.0 / 27.0).round() as i64
}

/// PCR de la fenêtre de 2.4.
#[derive(Debug, Clone, Copy)]
struct Entry {
    slot: Slot,
    /// PCR déroulé (ticks ; arithmétique modulaire sur 64 bits).
    y: i64,
    /// L'intervalle depuis le PCR précédent est valide.
    valid: bool,
    /// Premier 1.4 du PID dans [PCR précédent, ce PCR].
    cause: Option<u64>,
    judged: bool,
}

/// Sommes des moindres carrés, coordonnées relatives à l'origine de la droite.
#[derive(Debug, Clone, Copy, Default)]
struct Sums {
    n: i128,
    sx: i128,
    sy: i128,
    sxx: i128,
    sxy: i128,
}

impl Sums {
    /// Sommes avec le point (`x`, `y`) en plus ; `None` si l'une dépasse 128 bits.
    fn with(&self, x: i128, y: i128) -> Option<Sums> {
        Some(Sums {
            n: self.n.checked_add(1)?,
            sx: self.sx.checked_add(x)?,
            sy: self.sy.checked_add(y)?,
            sxx: self.sxx.checked_add(x.checked_mul(x)?)?,
            sxy: self.sxy.checked_add(x.checked_mul(y)?)?,
        })
    }

    fn sub(&mut self, o: &Sums) {
        self.n -= o.n;
        self.sx -= o.sx;
        self.sy -= o.sy;
        self.sxx -= o.sxx;
        self.sxy -= o.sxy;
    }

    /// Mêmes points, origine déplacée de (`cx`, `cy`) : exact ; `None` si une somme dépasse
    /// 128 bits.
    fn shifted(&self, cx: i128, cy: i128) -> Option<Sums> {
        let Sums {
            n,
            sx,
            sy,
            sxx,
            sxy,
        } = *self;
        let ncx = n.checked_mul(cx)?;
        Some(Sums {
            n,
            sxx: sxx
                .checked_sub(cx.checked_mul(sx)?.checked_mul(2)?)?
                .checked_add(ncx.checked_mul(cx)?)?,
            sxy: sxy
                .checked_sub(cy.checked_mul(sx)?)?
                .checked_sub(cx.checked_mul(sy)?)?
                .checked_add(ncx.checked_mul(cy)?)?,
            sx: sx.checked_sub(ncx)?,
            sy: sy.checked_sub(n.checked_mul(cy)?)?,
        })
    }
}

/// Panier de la droite de la minute : PCR retenus pendant `width` ticks de PCR.
#[derive(Debug, Clone, Copy)]
struct Bucket {
    index: i64,
    sums: Sums,
}

/// Droite des moindres carrés de la dernière minute (mesure informative).
#[derive(Debug)]
struct MeanLine {
    /// Largeur d'un panier (ticks de PCR).
    width: i64,
    /// Origine des coordonnées : (offset, PCR déroulé).
    origin: Option<(u64, i64)>,
    /// PCR déroulé du début du segment (numérotation des paniers).
    start: i64,
    /// Dernier PCR retenu.
    last: Option<i64>,
    buckets: VecDeque<Bucket>,
    total: Sums,
}

/// Droite : PCR (relatif à l'origine) = moyenne + pente × (x − moyenne des x).
#[derive(Debug, Clone, Copy)]
struct Line {
    sums: Sums,
    /// Ticks par octet.
    slope: f64,
}

impl Line {
    /// Écart (ticks) du point (`x`, `y`), coordonnées relatives à l'origine.
    #[allow(clippy::cast_precision_loss, reason = "écarts au centre, petits")]
    fn deviation(&self, x: i128, y: i128) -> f64 {
        let n = self.sums.n;
        // Centré exact sur 128 bits, à défaut en flottant (jamais de panique).
        let centred = |v: i128, s: i128| {
            n.checked_mul(v)
                .and_then(|nv| nv.checked_sub(s))
                .map_or_else(|| n as f64 * v as f64 - s as f64, |c| c as f64)
        };
        let cy = centred(y, self.sums.sy);
        let cx = centred(x, self.sums.sx);
        (cy - self.slope * cx) / n as f64
    }

    /// Débit moyen (bit/s) : 8 × 27 MHz / pente.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "pente positive, débit borné"
    )]
    fn bps(&self) -> Option<u64> {
        (self.slope > 0.0).then(|| (216_000_000.0 / self.slope).round() as u64)
    }
}

impl MeanLine {
    fn new(width: i64) -> MeanLine {
        MeanLine {
            width: width.max(1),
            origin: None,
            start: 0,
            last: None,
            buckets: VecDeque::with_capacity(MEAN_BUCKETS),
            total: Sums::default(),
        }
    }

    /// Nouveau segment : la droite repart du prochain PCR.
    fn restart(&mut self) {
        self.origin = None;
        self.last = None;
        self.buckets.clear();
        self.total = Sums::default();
    }

    /// PCR retenus dans la fenêtre.
    #[cfg(test)]
    fn samples(&self) -> usize {
        usize::try_from(self.total.n).unwrap_or(usize::MAX)
    }

    /// PCR vu à l'offset `offset` : retenu s'il suit le dernier retenu d'au moins
    /// [`MEAN_RATE_DECIMATION_TICKS`] ; rend ses coordonnées dans le repère de la droite.
    /// Coût O(1), O([`MEAN_BUCKETS`]) quand l'origine est déplacée.
    fn add(&mut self, offset: u64, y: i64, steps: &mut u64) -> (i128, i128) {
        let (ox, oy) = *self.origin.get_or_insert_with(|| {
            self.start = y;
            (offset, y)
        });
        let mut x = i128::from(offset) - i128::from(ox);
        let mut dy = i128::from(y.wrapping_sub(oy));
        if x.abs() > MEAN_SPAN || dy.abs() > MEAN_SPAN {
            // Origine déplacée sur ce PCR : sommes recalculées exactement.
            *steps += MEAN_BUCKETS as u64;
            let shifted: Option<Vec<Sums>> =
                self.buckets.iter().map(|b| b.sums.shifted(x, dy)).collect();
            match (shifted, self.total.shifted(x, dy)) {
                (Some(buckets), Some(total)) => {
                    for (b, s) in self.buckets.iter_mut().zip(buckets) {
                        b.sums = s;
                    }
                    self.total = total;
                    self.origin = Some((offset, y));
                    (x, dy) = (0, 0);
                }
                // Sommes hors de 128 bits : la droite repart de ce PCR.
                _ => return self.restart_at(offset, y, steps),
            }
        }
        *steps += 1;
        if self
            .last
            .is_some_and(|l| y.wrapping_sub(l) < MEAN_RATE_DECIMATION_TICKS)
        {
            return (x, dy);
        }
        self.last = Some(y);
        let index = y.wrapping_sub(self.start) / self.width;
        if self.buckets.back().is_none_or(|b| b.index != index) {
            self.buckets.push_back(Bucket {
                index,
                sums: Sums::default(),
            });
        }
        let horizon = index.saturating_sub(MEAN_BUCKETS_I64 - 1);
        while let Some(front) = self.buckets.front()
            && (front.index < horizon || self.buckets.len() > MEAN_BUCKETS)
        {
            *steps += 1;
            self.total.sub(&front.sums);
            self.buckets.pop_front();
        }
        let bucket = self.buckets.back().and_then(|b| b.sums.with(x, dy));
        match (bucket, self.total.with(x, dy)) {
            (Some(b), Some(total)) => {
                if let Some(back) = self.buckets.back_mut() {
                    back.sums = b;
                }
                self.total = total;
                (x, dy)
            }
            // Sommes hors de 128 bits : la droite repart de ce PCR.
            _ => self.restart_at(offset, y, steps),
        }
    }

    /// La droite repart du PCR (`offset`, `y`), qui devient son origine et son premier point.
    fn restart_at(&mut self, offset: u64, y: i64, steps: &mut u64) -> (i128, i128) {
        self.restart();
        self.add(offset, y, steps)
    }

    /// Droite courante (au moins deux PCR retenus, offsets distincts).
    #[allow(
        clippy::cast_precision_loss,
        reason = "sommes exactes, rapport en flottant"
    )]
    fn line(&self) -> Option<Line> {
        let s = self.total;
        if s.n < 2 {
            return None;
        }
        // Arithmétique vérifiée : hors de 128 bits, pas de droite (jamais de panique).
        let den =
            s.n.checked_mul(s.sxx)?
                .checked_sub(s.sx.checked_mul(s.sx)?)?;
        if den <= 0 {
            return None;
        }
        let num =
            s.n.checked_mul(s.sxy)?
                .checked_sub(s.sx.checked_mul(s.sy)?)?;
        Some(Line {
            sums: s,
            slope: num as f64 / den as f64,
        })
    }
}

/// État lourd d'un PID de PCR : dernier PCR, fenêtre de 2.4, droite de la minute, tranche
/// ouverte de la mesure informative.
#[derive(Debug)]
struct Track {
    /// Dernier PCR : (paquet, offset, valeur brute, valeur déroulée).
    last: Option<(Slot, u64, i64)>,
    /// `discontinuity_indicator` vu sur un paquet du PID depuis le dernier PCR.
    flagged: bool,
    /// Discontinuités déclarées déjà vues par ce PID ([`PcrChecks::declare`]).
    declared_seen: u32,
    ring: VecDeque<Entry>,
    mean: MeanLine,
    slice: Option<PcrInfoRow>,
    /// Derniers intervalles valides du PID : (ΔPCR, Δoctets) ; leur débit médian est le débit
    /// propre du PID pour 2.3a.
    rates: VecDeque<(i64, u64)>,
}

impl Track {
    fn new(width: i64) -> Track {
        Track {
            last: None,
            flagged: false,
            declared_seen: 0,
            ring: VecDeque::with_capacity(RING + 1),
            mean: MeanLine::new(width),
            slice: None,
            rates: VecDeque::with_capacity(RATES_OF),
        }
    }
}

/// État léger d'un PID (tableau de 8 192).
#[derive(Debug, Clone, Copy, Default)]
struct PidState {
    watched: bool,
    ever: bool,
    pcrs: u64,
    rep: Counts,
    disc: Counts,
    /// 2.4 : `checks` = PCR évalués.
    acc: Counts,
    judged: u64,
    mean_bps: Option<u64>,
    /// Dernier 1.4 du PID, et premier 1.4 depuis le dernier PCR (inclus).
    cc_last: Option<u64>,
    cc_pending: Option<u64>,
    /// 2.3a : `since_packet` du dernier trou confirmé sans attendre le PCR suivant (ce PCR ne
    /// le redonne pas).
    rep_confirmed: Option<u64>,
    /// Époque du temps de référence au dernier PCR du PID.
    pcr_epoch: u64,
    /// Dernier PCR (placement de `tr-pcr-accuracy-vbr`).
    last_slot: Option<Slot>,
    vbr_reported: bool,
}

/// Contrôles du PCR d'une analyse.
#[allow(
    clippy::struct_excessive_bools,
    reason = "un drapeau par indicateur actif, et l'état de la passe"
)]
pub(crate) struct PcrChecks {
    rep_on: bool,
    disc_on: bool,
    acc_on: bool,
    rep_ms: u64,
    disc_ticks: i64,
    accuracy_ns: f64,
    bucket_width: i64,
    deadlines: Deadlines,
    pids: Vec<PidState>,
    tracks: Vec<Option<Box<Track>>>,
    info: Vec<PcrInfoRow>,
    timebase: bool,
    finished: bool,
    fired: Vec<(Key, u64)>,
    /// 2.3a candidats (échéance franchie entre deux PCR), en attente du PCR suivant du PID.
    rep_pending: BTreeMap<u16, Pending>,
    /// Confirmations anticipées par l'arrivée : (arrivée, PID, identifiant de candidate). Celles
    /// du PID de référence, et celles d'un autre PID une fois acquise la preuve du temps de
    /// référence.
    rep_confirm: BTreeSet<(i64, u16, u64)>,
    /// Confirmations anticipées d'un autre PID, première preuve : (temps de référence, PID,
    /// identifiant). Franchie, la candidate passe dans `rep_confirm` à l'arrivée
    /// `Pending::arrival_proof`.
    rep_confirm_ref: BTreeSet<(i64, u16, u64)>,
    /// Candidates d'un autre PID dont le PCR de référence suivant n'est pas encore venu : (PID,
    /// époque de son PCR, identifiant).
    rep_awaiting: Vec<(u16, u64, u64)>,
    rep_next_id: u64,
    /// Temps de référence de l'horloge (PID, T) : courant, et dernier pris en compte.
    ref_now: Option<(u16, i64)>,
    ref_seen: Option<(u16, i64)>,
    /// Époque : nombre de changements du temps de référence ; ses derniers temps.
    epoch: u64,
    /// Discontinuités déclarées atteintes ([`PcrChecks::declare`]).
    declared: u32,
    ref_times: VecDeque<(u64, i64)>,
    /// Offset du dernier créneau vu (fin du flux, pour `finish`).
    last_offset: u64,
    /// Pas de travail par PCR (jugement, droite) : borne de coût des tests.
    steps: u64,
}

impl PcrChecks {
    pub(crate) fn new(cfg: &TrConfig) -> PcrChecks {
        PcrChecks {
            rep_on: cfg.is_enabled(Indicator::PcrRepetition),
            disc_on: cfg.is_enabled(Indicator::PcrDiscontinuity),
            acc_on: cfg.is_enabled(Indicator::PcrAccuracy),
            rep_ms: millis(cfg.pcr_interval),
            disc_ticks: ticks(cfg.pcr_discontinuity),
            accuracy_ns: f64::from(cfg.pcr_accuracy_ns),
            bucket_width: (ticks(cfg.mean_rate_window) / MEAN_BUCKETS_I64)
                .clamp(1, MAX_BUCKET_TICKS),
            deadlines: Deadlines::per_pid(cfg.pcr_interval),
            pids: vec![PidState::default(); PIDS],
            tracks: (0..PIDS).map(|_| None).collect(),
            info: Vec::new(),
            timebase: false,
            finished: false,
            fired: Vec::new(),
            rep_pending: BTreeMap::new(),
            rep_confirm: BTreeSet::new(),
            rep_confirm_ref: BTreeSet::new(),
            rep_awaiting: Vec::new(),
            rep_next_id: 0,
            ref_now: None,
            ref_seen: None,
            epoch: 0,
            declared: 0,
            ref_times: VecDeque::with_capacity(REF_TIMES + 1),
            last_offset: 0,
            steps: 0,
        }
    }

    fn active(&self) -> bool {
        self.rep_on || self.disc_on || self.acc_on
    }

    /// (fenêtre de 2.4, PCR de la droite de la minute) du PID.
    #[cfg(test)]
    fn footprint(&self, pid: u16) -> (usize, usize) {
        self.tracks[usize::from(pid) % PIDS]
            .as_ref()
            .map_or((0, 0), |t| (t.ring.len(), t.mean.samples()))
    }

    /// Temps de référence de l'horloge de la passe (voir `TrAnalyzer::reference_time`).
    pub(crate) fn reference_time(&mut self, time: Option<(u16, i64)>) {
        self.ref_now = time;
    }

    /// Temps de référence de l'époque `e` (le plus ancien gardé si elle est oubliée : plus tard,
    /// donc plus exigeant) ; `None` si l'époque n'est pas encore venue.
    fn ref_time_at(&self, e: u64) -> Option<i64> {
        if e > self.epoch {
            return None;
        }
        let front = self.ref_times.front()?;
        if e < front.0 {
            return Some(front.1);
        }
        self.ref_times
            .get(usize::try_from(e - front.0).ok()?)
            .map(|x| x.1)
    }

    /// Nouveau temps de référence : nouvelle époque, candidates en attente de leur PCR de
    /// référence suivant mises en file.
    fn advance_reference(&mut self, limit: i64) {
        if self.ref_now == self.ref_seen {
            return;
        }
        self.ref_seen = self.ref_now;
        let Some((_, t)) = self.ref_now else {
            return;
        };
        self.epoch += 1;
        self.ref_times.push_back((self.epoch, t));
        if self.ref_times.len() > REF_TIMES {
            self.ref_times.pop_front();
        }
        let awaiting = std::mem::take(&mut self.rep_awaiting);
        for (pid, e, id) in awaiting {
            match self.ref_time_at(e + 1) {
                Some(next) => {
                    self.rep_confirm_ref
                        .insert((next.saturating_add(limit), pid, id));
                }
                None => self.rep_awaiting.push((pid, e, id)),
            }
        }
    }

    fn rep_limit(&self) -> i64 {
        i64::try_from(self.rep_ms)
            .unwrap_or(i64::MAX)
            .saturating_mul(27_000)
    }

    /// Échéances d'un créneau : 2.3a.
    pub(crate) fn tick(&mut self, slot: Slot, programs: &Programs, out: &mut Vec<TrOutput>) {
        self.last_offset = slot.offset;
        if slot.arrival.is_none() {
            return;
        }
        self.timebase = true;
        if !self.rep_on {
            return;
        }
        let limit = self.rep_limit();
        self.advance_reference(limit);
        let mut fired = std::mem::take(&mut self.fired);
        fired.clear();
        self.deadlines.tick(slot.arrival, &mut fired);
        for &(k, since) in &fired {
            let Key::Pid(pid) = k else {
                continue;
            };
            let at = usize::from(pid) % PIDS;
            let st = &mut self.pids[at];
            let m = occurrence(&PCR_REPETITION, Indicator::PcrRepetition)
                .estimated()
                .param("limit_ms", Param::UInt(self.rep_ms))
                .param("since_packet", Param::UInt(since));
            let mut m = place(programs, m, slot, Some(pid));
            if let Some(c) = st.cc_pending {
                m = m.cause(Cause::indicator(Indicator::Continuity, c));
            }
            // Après un PCR, candidate jusqu'au PCR suivant ; sans PCR encore (compteur parti de
            // la PMT), rien à mesurer : l'occurrence sort.
            if self.tracks[at].as_ref().is_some_and(|t| t.last.is_some()) {
                let id = self.rep_next_id;
                self.rep_next_id += 1;
                let pcr_epoch = st.pcr_epoch;
                let arrival_proof = slot
                    .arrival
                    .unwrap_or(0)
                    .saturating_add(CONFIRM_MARGIN_TICKS);
                match self.ref_now {
                    // PID de référence : par l'arrivée, au-delà de la marge d'extrapolation.
                    Some((r, _)) if r == pid => {
                        self.rep_confirm.insert((arrival_proof, pid, id));
                    }
                    // Autre PID : par le temps des PCR de référence d'abord, puis par l'arrivée
                    // (voir `CONFIRM_MARGIN_TICKS`).
                    Some(_) => match self.ref_time_at(pcr_epoch + 1) {
                        Some(next) => {
                            self.rep_confirm_ref
                                .insert((next.saturating_add(limit), pid, id));
                        }
                        None => self.rep_awaiting.push((pid, pcr_epoch, id)),
                    },
                    // Sans temps de référence : au PCR suivant (ou à la fin).
                    None => {}
                }
                self.rep_pending.insert(
                    pid,
                    Pending {
                        message: m,
                        id,
                        since,
                        arrival_proof,
                    },
                );
            } else {
                // Aucun PCR depuis la PMT qui déclare le PID : rien à mesurer, l'occurrence sort.
                st.rep.errors += 1;
                let m = occurrence(&PCR_ABSENT, Indicator::PcrRepetition)
                    .estimated()
                    .param("limit_ms", Param::UInt(self.rep_ms))
                    .param("since_packet", Param::UInt(since));
                out.push(TrOutput::Occurrence {
                    indicator: Indicator::PcrRepetition,
                    message: place(programs, m, slot, Some(pid)),
                });
            }
        }
        self.fired = fired;
        // Candidates d'un autre PID : le temps de référence courant dépasse T_next + seuil ;
        // reste la preuve de l'arrivée.
        let t_ref = self.ref_seen.map_or(i64::MIN, |r| r.1);
        while let Some(&(when, pid, id)) = self.rep_confirm_ref.first() {
            if t_ref <= when {
                break;
            }
            self.rep_confirm_ref.pop_first();
            if let Some(p) = self.rep_pending.get(&pid).filter(|p| p.id == id) {
                self.rep_confirm.insert((p.arrival_proof, pid, id));
            }
        }
        // Candidates dont l'échéance d'arrivée est dépassée.
        let now = slot.arrival.unwrap_or(i64::MIN);
        while let Some(&(when, pid, id)) = self.rep_confirm.first() {
            if now <= when {
                break;
            }
            self.rep_confirm.pop_first();
            if self.rep_pending.get(&pid).is_some_and(|p| p.id == id) {
                self.confirm_repetition(pid, out);
            }
        }
    }

    /// 2.3a au PCR `slot` du PID (`since` : paquet du PCR précédent, `measured` : intervalle
    /// mesuré, en ticks) : la candidate est confirmée ou démentie ; sans candidate, un intervalle
    /// trop long donne l'occurrence à ce PCR, s'il a une arrivée.
    #[allow(clippy::too_many_arguments, reason = "contexte d'un PCR, appel unique")]
    fn repetition_at_pcr(
        &mut self,
        slot: Slot,
        pid: u16,
        since: u64,
        measured: Option<i64>,
        cause: Option<Cause>,
        programs: &Programs,
        out: &mut Vec<TrOutput>,
    ) {
        let late = measured.map(|m| m > self.rep_limit());
        // Les entrées de file de la candidate sont périmées (identifiant), ignorées plus tard.
        let pending = self.rep_pending.remove(&pid);
        let message = match (pending, late) {
            // Candidate démentie par le PCR : l'extrapolation avait dépassé.
            (Some(_), Some(false)) | (None, None | Some(false)) => return,
            (Some(p), _) => p.message,
            // Intervalle trop long sans candidate (extrapolation en retard, ou PCR précédent
            // d'avant la base de temps) : au PCR, s'il a une arrivée et si ce trou n'a pas déjà
            // été confirmé sans attendre ce PCR (une seule occurrence par trou).
            (None, Some(true)) => {
                let st = &self.pids[usize::from(pid) % PIDS];
                if slot.arrival.is_none() || st.rep_confirmed == Some(since) {
                    return;
                }
                let m = occurrence(&PCR_REPETITION, Indicator::PcrRepetition)
                    .estimated()
                    .param("limit_ms", Param::UInt(self.rep_ms))
                    .param("since_packet", Param::UInt(since));
                let m = place(programs, m, slot, Some(pid));
                match cause {
                    Some(c) => m.cause(c),
                    None => m,
                }
            }
        };
        self.pids[usize::from(pid) % PIDS].rep.errors += 1;
        out.push(TrOutput::Occurrence {
            indicator: Indicator::PcrRepetition,
            message,
        });
    }

    /// Confirme la candidate 2.3a du PID, s'il y en a une.
    fn confirm_repetition(&mut self, pid: u16, out: &mut Vec<TrOutput>) {
        if let Some(p) = self.rep_pending.remove(&pid) {
            let st = &mut self.pids[usize::from(pid) % PIDS];
            st.rep.errors += 1;
            st.rep_confirmed = Some(p.since);
            out.push(TrOutput::Occurrence {
                indicator: Indicator::PcrRepetition,
                message: p.message,
            });
        }
    }

    /// Fin du flux ou PID retiré : la candidate du PID n'est confirmée que si les octets reçus
    /// depuis son dernier PCR durent plus que le seuil au débit médian du PID (ruling T13,
    /// tour 3) ; sinon elle est oubliée (le flux finit avant que le trou soit prouvé).
    fn settle_repetition(&mut self, pid: u16, out: &mut Vec<TrOutput>) {
        let at = usize::from(pid) % PIDS;
        let proven = self.tracks[at].as_ref().is_some_and(|t| {
            t.last.is_some_and(|(prev, _, _)| {
                bytes_duration(&t.rates, self.last_offset.saturating_sub(prev.offset))
                    .is_some_and(|g| g > self.rep_limit())
            })
        });
        if proven {
            self.confirm_repetition(pid, out);
        } else {
            self.rep_pending.remove(&pid);
        }
    }

    /// Discontinuité déclarée hors bande atteinte : le PCR suivant de chaque PID de PCR est lu
    /// comme s'il portait `discontinuity_indicator` (ni 2.3b, ni intervalle 2.3a ou 2.4 à
    /// travers la jonction).
    /// O(1) : chaque PID constate la nouvelle déclaration à son PCR suivant.
    pub(crate) fn declare(&mut self) {
        self.declared = self.declared.wrapping_add(1);
    }

    /// Un 1.4 sur le PID `pid` au paquet `packet` (lien de cause).
    pub(crate) fn cc_error(&mut self, pid: u16, packet: u64) {
        let st = &mut self.pids[usize::from(pid) % PIDS];
        st.cc_last = Some(packet);
        st.cc_pending.get_or_insert(packet);
    }

    /// Champ d'adaptation (`None` : illisible ou absent) d'un paquet analysé du PID.
    pub(crate) fn packet(
        &mut self,
        slot: Slot,
        pid: u16,
        af: Option<AdaptationField>,
        programs: &Programs,
        out: &mut Vec<TrOutput>,
    ) {
        let at = usize::from(pid) % PIDS;
        if !self.active() || !self.pids[at].watched {
            return;
        }
        let Some(af) = af else {
            return;
        };
        match af.pcr {
            Some(pcr) => {
                let raw = u64::try_from(i128::from(pcr.ticks()).rem_euclid(PCR_WRAP)).unwrap_or(0);
                self.on_pcr(slot, pid, raw, af.discontinuity, programs, out);
            }
            None if af.discontinuity => {
                if let Some(t) = self.tracks[at].as_mut() {
                    t.flagged = true;
                }
            }
            None => {}
        }
    }

    fn on_pcr(
        &mut self,
        slot: Slot,
        pid: u16,
        raw: u64,
        disc: bool,
        programs: &Programs,
        out: &mut Vec<TrOutput>,
    ) {
        let at = usize::from(pid) % PIDS;
        let width = self.bucket_width;
        let declared = self.declared;
        let track = self.tracks[at].get_or_insert_with(|| {
            let mut t = Track::new(width);
            t.declared_seen = declared;
            Box::new(t)
        });
        let st = &mut self.pids[at];
        st.pcrs += 1;
        st.last_slot = Some(slot);
        st.pcr_epoch = self.epoch;
        // Cause : premier 1.4 dans [PCR précédent, ce PCR] ; aucun avant le premier PCR.
        let cause = st.cc_pending.take().filter(|_| track.last.is_some());
        st.cc_pending = (st.cc_last == Some(slot.index)).then_some(slot.index);
        let crossed = std::mem::replace(&mut track.declared_seen, declared) != declared;
        let disc = disc || std::mem::take(&mut track.flagged) || crossed;
        let cause_of =
            |c: Option<u64>| c.map(|packet| Cause::indicator(Indicator::Continuity, packet));
        // `valid` : intervalle valide pour 2.4 ; `continuous` : la droite de la minute continue
        // (ni indicateur, ni recul, ni saut, octets croissants).
        let mut rep_check: Option<(u64, Option<i64>)> = None;
        let (valid, continuous, y) = match track.last {
            None => (false, false, 0),
            Some((prev, praw, py)) => {
                let d = wrapped_delta(praw, raw);
                if self.rep_on {
                    st.rep.checks += 1;
                }
                if self.disc_on && !disc {
                    st.disc.checks += 1;
                    if d < 0 || d > self.disc_ticks {
                        st.disc.errors += 1;
                        let m = occurrence(&PCR_DISCONTINUITY, Indicator::PcrDiscontinuity)
                            .param("delta_ms", Param::Int(round_div(i128::from(d), 27_000)));
                        let mut m = place(programs, m, slot, Some(pid));
                        if let Some(c) = cause_of(cause) {
                            m = m.cause(c);
                        }
                        out.push(TrOutput::Occurrence {
                            indicator: Indicator::PcrDiscontinuity,
                            message: m,
                        });
                    }
                }
                let forward = !disc && slot.offset > prev.offset;
                let valid = forward && d > 0 && d <= VALID_INTERVAL_TICKS;
                // Saut mesuré contre l'horloge d'arrivée, à défaut contre MEAN_RESTART_TICKS.
                let jump = match (prev.arrival, slot.arrival) {
                    (Some(a0), Some(a1)) => {
                        (i128::from(d) - (i128::from(a1) - i128::from(a0))).abs()
                            > i128::from(self.disc_ticks)
                    }
                    _ => d > MEAN_RESTART_TICKS,
                };
                let continuous = forward && d >= 0 && !jump;
                // 2.3a : voir `repetition_interval`.
                let measured = repetition_interval(&track.rates, prev, slot, d, valid);
                if valid {
                    if track.rates.len() == RATES_OF {
                        track.rates.pop_front();
                    }
                    track.rates.push_back((d, slot.offset - prev.offset));
                }
                rep_check = Some((prev.index, measured));
                (valid, continuous, py.wrapping_add(d))
            }
        };
        track.last = Some((slot, raw, y));
        if crossed {
            // Jonction déclarée (segment perdu compris) : aucun intervalle 2.3a à travers elle,
            // ses octets d'avant ne sont pas forcément arrivés ; une candidate est oubliée.
            rep_check = None;
            self.rep_pending.remove(&pid);
        }
        if self.rep_on {
            if let Some((since, measured)) = rep_check {
                self.repetition_at_pcr(slot, pid, since, measured, cause_of(cause), programs, out);
            }
            self.deadlines
                .start(Key::Pid(pid), slot.index, slot.arrival);
        }
        if !self.acc_on {
            return;
        }
        let Some(track) = self.tracks[at].as_mut() else {
            return;
        };
        track.ring.push_back(Entry {
            slot,
            y,
            valid,
            cause,
            judged: false,
        });
        if track.ring.len() > RING {
            track.ring.pop_front();
        }
        if track.ring.len() > ACCURACY_HALF_WINDOW {
            let k = track.ring.len() - 1 - ACCURACY_HALF_WINDOW;
            self.judge(pid, k, programs, out);
        }
        self.mean(pid, slot, continuous, y);
    }

    /// Mesure informative du PCR (`continuous` : la droite continue depuis le PCR précédent ;
    /// sinon elle repart de ce PCR, et le débit moyen périmé est effacé jusqu'à la nouvelle
    /// droite).
    fn mean(&mut self, pid: u16, slot: Slot, continuous: bool, y: i64) {
        let at = usize::from(pid) % PIDS;
        let Some(track) = self.tracks[at].as_mut() else {
            return;
        };
        if !continuous {
            track.mean.restart();
            self.pids[at].mean_bps = None;
        }
        let (x, dy) = track.mean.add(slot.offset, y, &mut self.steps);
        let Some(line) = track.mean.line() else {
            return;
        };
        let bps = line.bps();
        self.pids[at].mean_bps = bps;
        let (Some(arrival), Some(bps)) = (slot.arrival, bps) else {
            return;
        };
        let dev = ticks_to_ns(line.deviation(x, dy));
        let slice = arrival.div_euclid(SLICE_TICKS);
        if track.slice.is_some_and(|s| s.slice != slice)
            && let Some(done) = track.slice.take()
        {
            self.info.push(done);
        }
        let row = track.slice.get_or_insert(PcrInfoRow {
            pid,
            slice,
            mean_bps: bps,
            dev_min_ns: dev,
            dev_max_ns: dev,
            pcrs: 0,
        });
        row.mean_bps = bps;
        row.dev_min_ns = row.dev_min_ns.min(dev);
        row.dev_max_ns = row.dev_max_ns.max(dev);
        row.pcrs = row.pcrs.saturating_add(1);
    }

    /// Juge le PCR de rang `k` de la fenêtre du PID (2.4).
    fn judge(&mut self, pid: u16, k: usize, programs: &Programs, out: &mut Vec<TrOutput>) {
        let at = usize::from(pid) % PIDS;
        let Some(track) = self.tracks[at].as_mut() else {
            return;
        };
        let Some(e) = track.ring.get_mut(k) else {
            return;
        };
        if e.judged {
            return;
        }
        e.judged = true;
        let e = *e;
        self.steps += RING as u64;
        let st = &mut self.pids[at];
        st.judged += 1;
        let Some(err) = accuracy(&track.ring, k) else {
            return;
        };
        st.acc.checks += 1;
        let err_ns = err * 1_000.0 / 27.0;
        if err_ns.abs() <= self.accuracy_ns {
            return;
        }
        st.acc.errors += 1;
        let m = occurrence(&PCR_ACCURACY, Indicator::PcrAccuracy)
            .param("error_ns", Param::Int(ticks_to_ns(err)));
        let mut m = place(programs, m, e.slot, Some(pid));
        if let Some(packet) = e.cause {
            m = m.cause(Cause::indicator(Indicator::Continuity, packet));
        }
        out.push(TrOutput::Occurrence {
            indicator: Indicator::PcrAccuracy,
            message: m,
        });
    }

    /// Juge les PCR restants du PID et clôt sa tranche ouverte.
    fn flush(&mut self, pid: u16, programs: &Programs, out: &mut Vec<TrOutput>) {
        let at = usize::from(pid) % PIDS;
        let n = self.tracks[at].as_ref().map_or(0, |t| t.ring.len());
        for k in 0..n {
            self.judge(pid, k, programs, out);
        }
        if let Some(row) = self.tracks[at].as_mut().and_then(|t| t.slice.take()) {
            self.info.push(row);
        }
    }

    /// `pid` est (ou n'est plus) un PID de PCR d'une PMT gardée. Un PID qui cesse de l'être est
    /// jugé jusqu'au bout, puis son état lourd est libéré.
    pub(crate) fn watch(
        &mut self,
        pid: u16,
        on: bool,
        slot: Slot,
        programs: &Programs,
        out: &mut Vec<TrOutput>,
    ) {
        let at = usize::from(pid) % PIDS;
        if !self.active() || self.pids[at].watched == on {
            return;
        }
        self.pids[at].watched = on;
        if on {
            self.pids[at].ever = true;
            // 2.3a dès la PMT qui le déclare : un PID de PCR sans aucun PCR est un défaut
            // (`tr-pcr-absent`), sauf sans aucune base de temps (l'échéance n'échoit jamais).
            if self.rep_on && self.tracks[at].as_ref().is_none_or(|t| t.last.is_none()) {
                self.deadlines
                    .start(Key::Pid(pid), slot.index, slot.arrival);
            }
        } else {
            self.flush(pid, programs, out);
            self.settle_repetition(pid, out);
            self.tracks[at] = None;
            self.deadlines.stop(Key::Pid(pid));
        }
    }

    /// Fin du flux : PCR restants jugés, tranches closes, `tr-pcr-accuracy-vbr` des PID non
    /// évaluables (une fois).
    pub(crate) fn finish(&mut self, programs: &Programs, out: &mut Vec<TrOutput>) {
        if !self.active() {
            return;
        }
        self.finished = true;
        let pending: Vec<u16> = self.rep_pending.keys().copied().collect();
        for pid in pending {
            self.settle_repetition(pid, out);
        }
        for pid in 0..u16::try_from(PIDS).unwrap_or(u16::MAX) {
            if self.tracks[usize::from(pid)].is_some() {
                self.flush(pid, programs, out);
            }
        }
        if !self.acc_on || !self.timebase {
            return;
        }
        for pid in 0..u16::try_from(PIDS).unwrap_or(u16::MAX) {
            let st = &mut self.pids[usize::from(pid)];
            if st.vbr_reported || accuracy_state(st, true) != IndicatorState::NotEvaluable {
                continue;
            }
            let Some(slot) = st.last_slot else {
                continue;
            };
            st.vbr_reported = true;
            out.push(TrOutput::Info(place(
                programs,
                info(&PCR_ACCURACY_VBR),
                slot,
                Some(pid),
            )));
        }
    }

    /// Lignes de la mesure informative closes depuis le dernier appel.
    pub(crate) fn take_info(&mut self) -> Vec<PcrInfoRow> {
        std::mem::take(&mut self.info)
    }

    /// Lignes d'état : 2.3a, 2.3b et 2.4 par PID de PCR suivi un jour (2.4 avec le débit moyen).
    pub(crate) fn rows(&self, programs: &Programs, v: &mut Vec<TrStateRow>) {
        let any = self.pids.iter().any(|s| s.ever);
        for (indicator, on) in [
            (Indicator::PcrRepetition, self.rep_on),
            (Indicator::PcrDiscontinuity, self.disc_on),
            (Indicator::PcrAccuracy, self.acc_on),
        ] {
            let row = |pid: Option<u16>, state, checks, mean_bps| TrStateRow {
                indicator,
                pid,
                program: pid.and_then(|p| programs.program_of(p)),
                state,
                checks,
                mean_bps,
            };
            if !on {
                v.push(row(None, IndicatorState::Disabled, 0, None));
                continue;
            }
            if !any {
                if self.finished {
                    v.push(row(None, IndicatorState::NotEvaluable, 0, None));
                }
                continue;
            }
            for (st, pid) in self.pids.iter().zip(0u16..).filter(|(s, _)| s.ever) {
                let none = st.pcrs == 0;
                // Sans aucun PCR, « non évaluable », sauf 2.3a donné (`tr-pcr-absent`).
                let timed = |c: Counts| {
                    if c.errors == 0 && (none || !self.timebase) {
                        IndicatorState::NotEvaluable
                    } else {
                        c.state(indicator)
                    }
                };
                v.push(match indicator {
                    Indicator::PcrRepetition => row(Some(pid), timed(st.rep), st.rep.checks, None),
                    Indicator::PcrDiscontinuity => {
                        let state = if none {
                            IndicatorState::NotEvaluable
                        } else {
                            st.disc.state(indicator)
                        };
                        row(Some(pid), state, st.disc.checks, None)
                    }
                    _ => row(
                        Some(pid),
                        accuracy_state(st, self.timebase),
                        st.acc.checks,
                        st.mean_bps,
                    ),
                });
            }
        }
    }
}

/// État de 2.4 d'un PID : avertissement s'il y a une occurrence ; sinon correct si au moins
/// 90 % des PCR jugés ont été évalués ; sinon non évaluable (en attente sans PCR jugé).
fn accuracy_state(st: &PidState, timebase: bool) -> IndicatorState {
    if st.acc.errors > 0 {
        IndicatorState::Warning
    } else if st.pcrs == 0 || !timebase {
        IndicatorState::NotEvaluable
    } else if st.judged == 0 {
        IndicatorState::Pending
    } else if st.acc.checks * 10 >= st.judged * EVALUATED_TENTHS {
        IndicatorState::Correct
    } else {
        IndicatorState::NotEvaluable
    }
}

/// Écart (ticks) du PCR de rang `k` à la droite des autres PCR de sa fenêtre, ou `None` s'il
/// n'est pas évaluable (fenêtre trop courte ou débit local variable). Coût O([`RING`]).
#[allow(clippy::cast_precision_loss, reason = "écarts locaux, petits")]
fn accuracy(ring: &VecDeque<Entry>, k: usize) -> Option<f64> {
    let mut lo = k;
    while lo > 0 && k - lo < ACCURACY_HALF_WINDOW && ring[lo].valid {
        lo -= 1;
    }
    let mut hi = k;
    while hi + 1 < ring.len() && hi - k < ACCURACY_HALF_WINDOW && ring[hi + 1].valid {
        hi += 1;
    }
    let intervals = (k - lo).saturating_sub(1) + (hi - k).saturating_sub(1);
    if intervals < ACCURACY_MIN_INTERVALS {
        return None;
    }
    // Débits (octets par tick) des intervalles non adjacents à k.
    let mut rates = [0f64; RING];
    let mut n = 0;
    for i in lo + 1..=hi {
        if i == k || i == k + 1 {
            continue;
        }
        let dx = ring[i].slot.offset.wrapping_sub(ring[i - 1].slot.offset) as f64;
        let dy = ring[i].y.wrapping_sub(ring[i - 1].y) as f64;
        rates[n] = dx / dy;
        n += 1;
    }
    let rates = &mut rates[..n];
    rates.sort_by(f64::total_cmp);
    let median = if n % 2 == 1 {
        rates[n / 2]
    } else {
        f64::midpoint(rates[n / 2 - 1], rates[n / 2])
    };
    if median <= 0.0
        || (rates[n - 1] - rates[0]) / median > f64::from(VBR_TOLERANCE_PPM) / 1_000_000.0
    {
        return None;
    }
    // Moindres carrés des autres PCR, repère centré sur k.
    let base = ring[k];
    let point = |i: usize| {
        let x = i128::from(ring[i].slot.offset) - i128::from(base.slot.offset);
        (x as f64, ring[i].y.wrapping_sub(base.y) as f64)
    };
    let others = || (lo..=hi).filter(|&i| i != k).map(point);
    let m = (hi - lo) as f64;
    let (sx, sy) = others().fold((0.0, 0.0), |(a, b), (x, y)| (a + x, b + y));
    let (mx, my) = (sx / m, sy / m);
    let (sxx, sxy) = others().fold((0.0, 0.0), |(a, b), (x, y)| {
        (a + (x - mx) * (x - mx), b + (x - mx) * (y - my))
    });
    if sxx <= 0.0 {
        return None;
    }
    let slope = sxy / sxx;
    // PCR_k (0 dans ce repère) moins la droite en x = 0.
    Some(-(my - slope * mx))
}

#[cfg(test)]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::assert_is_empty,
    clippy::many_single_char_names
)]
pub(crate) mod tests {
    use std::time::Duration;

    use ma_core::{ArrivalSource, Cause, Indicator, IndicatorState, Message, Param, VecSink};
    use ma_io::testing::MemSource;
    use ma_ts::{ArrivalClock, PacketFormat, PacketScanner, ScanEvent};

    use super::*;
    use crate::testmux::{SynthKind, SynthProgram, SynthStream};
    use crate::{SynthMux, TrAnalyzer, TrConfig, TrOutput};

    pub(crate) const NULL: u16 = 0x1FFF;
    pub(crate) const VIDEO: u16 = 0x100;
    pub(crate) const AUDIO: u16 = 0x101;
    /// Modulo du PCR.
    const WRAP: u64 = (1 << 33) * 300;
    const MS: i64 = 27_000;

    /// Analyse complète : scanner, horloge d'arrivée de la passe, analyseur, `finish`.
    pub(crate) fn run(p: &[[u8; 188]], cfg: TrConfig) -> (Vec<TrOutput>, TrAnalyzer) {
        let (mut out, mut a) = run_open(p, cfg);
        a.finish(&mut out);
        (out, a)
    }

    /// [`run`] sans `finish` : état de l'analyse pendant la passe.
    pub(crate) fn run_open(p: &[[u8; 188]], cfg: TrConfig) -> (Vec<TrOutput>, TrAnalyzer) {
        let bytes: Vec<u8> = p.iter().flatten().copied().collect();
        let src = MemSource::new(bytes);
        let mut sink = VecSink::default();
        let mut sc = PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
        let mut clock = ArrivalClock::new();
        let mut a = TrAnalyzer::new(cfg, PacketFormat::Ts188);
        let mut out = Vec::new();
        while let Some(ev) = sc.next_event(&mut sink).expect("source en mémoire") {
            let at = match &ev {
                ScanEvent::Packet(p) => {
                    if let Some(af) = p.packet.adaptation
                        && let Some(pcr) = af.pcr
                    {
                        clock.see(p.packet.header.pid, p.offset, pcr, af.discontinuity);
                    }
                    p.offset
                }
                ScanEvent::BadSync { offset, .. } | ScanEvent::BadAdaptation { offset, .. } => {
                    *offset
                }
                ScanEvent::Resync { lost, .. } => *lost,
            };
            a.reference_time(clock.reference_time());
            a.event(&ev, clock.arrival(at), &mut out);
        }
        (out, a)
    }

    pub(crate) fn pid(p: &[u8; 188]) -> u16 {
        u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])
    }

    pub(crate) fn of_pid(p: &[[u8; 188]], want: u16) -> Vec<usize> {
        (0..p.len()).filter(|&i| pid(&p[i]) == want).collect()
    }

    pub(crate) fn occ(out: &[TrOutput], ind: Indicator) -> Vec<&Message> {
        out.iter()
            .filter_map(|o| match o {
                TrOutput::Occurrence { indicator, message } if *indicator == ind => Some(message),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn infos<'a>(out: &'a [TrOutput], id: &str) -> Vec<&'a Message> {
        out.iter()
            .filter_map(|o| match o {
                TrOutput::Info(m) if m.id == id => Some(m),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn assert_none(out: &[TrOutput], ind: Indicator) {
        let v = occ(out, ind);
        assert!(v.is_empty(), "{v:?}");
    }

    pub(crate) fn param(m: &Message, name: &str) -> Option<Param> {
        m.params
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.clone())
    }

    pub(crate) fn uint(m: &Message, name: &str) -> u64 {
        match param(m, name) {
            Some(Param::UInt(v)) => v,
            other => panic!("{name} : {other:?} dans {m:?}"),
        }
    }

    pub(crate) fn int(m: &Message, name: &str) -> i64 {
        match param(m, name) {
            Some(Param::Int(v)) => v,
            other => panic!("{name} : {other:?} dans {m:?}"),
        }
    }

    pub(crate) fn state(a: &TrAnalyzer, ind: Indicator, pid: u16) -> Option<IndicatorState> {
        a.states()
            .into_iter()
            .find(|r| r.indicator == ind && r.pid == Some(pid))
            .map(|r| r.state)
    }

    /// Premier paquet dont l'arrivée dépasse celle de `since` de plus de `limit` ticks.
    pub(crate) fn first_after(m: &SynthMux, since: u64, limit: i64) -> u64 {
        let deadline = m.arrival(since) + limit;
        (since..m.packet_count())
            .find(|&i| m.arrival(i) > deadline)
            .expect("échéance dans le flux")
    }

    fn pcr_of(p: &[u8; 188]) -> Option<u64> {
        if p[3] & 0x20 == 0 || p[4] < 7 || p[5] & 0x10 == 0 {
            return None;
        }
        let b = &p[6..12];
        let base = u64::from(b[0]) << 25
            | u64::from(b[1]) << 17
            | u64::from(b[2]) << 9
            | u64::from(b[3]) << 1
            | u64::from(b[4] >> 7);
        Some(base * 300 + (u64::from(b[4] & 1) << 8 | u64::from(b[5])))
    }

    fn set_pcr(p: &mut [u8; 188], ticks: u64) {
        let ticks = ticks % WRAP;
        let (base, ext) = (ticks / 300, ticks % 300);
        p[6] = (base >> 25) as u8;
        p[7] = (base >> 17) as u8;
        p[8] = (base >> 9) as u8;
        p[9] = (base >> 1) as u8;
        p[10] = ((base & 1) as u8) << 7 | 0x7E | (ext >> 8) as u8;
        p[11] = ext as u8;
    }

    fn shift_pcr(p: &mut [u8; 188], ticks: i64) {
        let v = pcr_of(p).expect("paquet à PCR");
        set_pcr(p, (v as i64 + ticks).rem_euclid(WRAP as i64) as u64);
    }

    /// Paquets du PID porteurs d'un PCR.
    fn pcrs(p: &[[u8; 188]], want: u16) -> Vec<usize> {
        of_pid(p, want)
            .into_iter()
            .filter(|&i| pcr_of(&p[i]).is_some())
            .collect()
    }

    /// PCR décalé de `ticks` à partir du `from`-ième PCR de la vidéo (saut).
    fn jump(p: &mut [[u8; 188]], from: usize, ticks: i64) -> usize {
        let list = pcrs(p, VIDEO);
        for &i in &list[from..] {
            shift_pcr(&mut p[i], ticks);
        }
        list[from]
    }

    fn mux(seconds: f64) -> (SynthMux, Vec<[u8; 188]>) {
        let m = SynthMux::new(4_000_000, seconds);
        let p = m.packets();
        (m, p)
    }

    /// `mean_rate_window` au-delà de `MAX_MEAN_RATE_WINDOW` (10 min) vaut 10 min : paniers de
    /// 10 s au plus, comme le documente le réglage.
    #[test]
    fn mean_rate_window_is_capped_at_ten_minutes() {
        use crate::config::MAX_MEAN_RATE_WINDOW;
        use std::time::Duration;
        assert_eq!(
            ticks(MAX_MEAN_RATE_WINDOW) / MEAN_BUCKETS_I64,
            MAX_BUCKET_TICKS
        );
        let width = |window: Duration| {
            PcrChecks::new(&TrConfig {
                mean_rate_window: window,
                ..TrConfig::default()
            })
            .bucket_width
        };
        assert_eq!(width(Duration::from_secs(60)), 27_000_000);
        assert_eq!(width(MAX_MEAN_RATE_WINDOW), MAX_BUCKET_TICKS);
        assert_eq!(width(Duration::from_secs(3_600)), MAX_BUCKET_TICKS);
        assert_eq!(width(Duration::MAX), MAX_BUCKET_TICKS);
        assert_eq!(width(Duration::ZERO), 1);
    }

    #[ma_trace::covers("TS.TR2.PCRREP.01", "RPT.ARRIVAL.01")]
    #[test]
    fn removed_pcr_gives_one_repetition_error() {
        let (m, mut p) = mux(2.0);
        let list = pcrs(&p, VIDEO);
        // PCR retiré : indicateur à 0, ses octets restent en bourrage. Intervalle de 60 ms.
        p[list[30]][5] &= !0x10;
        let (out, a) = run(&p, TrConfig::default());
        let rep = occ(&out, Indicator::PcrRepetition);
        assert_eq!(rep.len(), 1, "{rep:?}");
        let r = rep[0];
        let since = list[29] as u64;
        assert_eq!(r.id, "tr-pcr-repetition");
        assert_eq!(r.arrival_source, Some(ArrivalSource::Estimated));
        assert_eq!(r.pid, Some(VIDEO));
        assert_eq!(r.program, Some(1));
        assert_eq!(uint(r, "limit_ms"), 40);
        assert_eq!(uint(r, "since_packet"), since);
        assert_eq!(r.packet, Some(first_after(&m, since, 40 * MS)));
        assert_eq!(r.severity, Indicator::PcrRepetition.severity());
        assert_eq!(r.cause, None);
        assert_none(&out, Indicator::PcrDiscontinuity);
        assert_none(&out, Indicator::PcrAccuracy);
        assert_eq!(
            state(&a, Indicator::PcrRepetition, VIDEO),
            Some(IndicatorState::Warning)
        );
        // Sans retrait : rien, état correct.
        let (_, p) = mux(2.0);
        let (out, a) = run(&p, TrConfig::default());
        assert!(out.is_empty(), "{out:?}");
        for i in [
            Indicator::PcrRepetition,
            Indicator::PcrDiscontinuity,
            Indicator::PcrAccuracy,
        ] {
            assert_eq!(state(&a, i, VIDEO), Some(IndicatorState::Correct), "{i:?}");
        }
    }

    #[ma_trace::covers("TS.TR2.PCRDIS.01", "RPT.ARRIVAL.01")]
    #[test]
    fn jump_of_500ms_is_an_error_unless_flagged() {
        let (_, mut p) = mux(4.0);
        let at = jump(&mut p, 30, 500 * MS);
        let (out, a) = run(&p, TrConfig::default());
        let dis = occ(&out, Indicator::PcrDiscontinuity);
        assert_eq!(dis.len(), 1, "{dis:?}");
        assert_eq!(dis[0].id, "tr-pcr-discontinuity");
        // 2.3b compare des valeurs de PCR : sans heure d'arrivée.
        assert_eq!(dis[0].arrival_source, None);
        assert_eq!(dis[0].packet, Some(at as u64));
        assert_eq!(dis[0].pid, Some(VIDEO));
        let d = int(dis[0], "delta_ms");
        assert!((529..=531).contains(&d), "{d}");
        // L'horloge d'arrivée ne suit pas le saut : ni 2.3a ni 2.4.
        assert_none(&out, Indicator::PcrRepetition);
        assert_none(&out, Indicator::PcrAccuracy);
        assert_eq!(
            state(&a, Indicator::PcrDiscontinuity, VIDEO),
            Some(IndicatorState::Warning)
        );
        // Annoncé par discontinuity_indicator : rien.
        let (_, mut p) = mux(4.0);
        let at = jump(&mut p, 30, 500 * MS);
        p[at][5] |= 0x80;
        let (out, _) = run(&p, TrConfig::default());
        assert!(out.is_empty(), "{out:?}");
    }

    #[ma_trace::covers("TS.TR2.PCRDIS.01")]
    #[test]
    fn backward_pcr_is_an_error() {
        let (_, mut p) = mux(4.0);
        let at = jump(&mut p, 30, -200 * MS);
        let (out, _) = run(&p, TrConfig::default());
        let dis = occ(&out, Indicator::PcrDiscontinuity);
        assert_eq!(dis.len(), 1, "{dis:?}");
        assert_eq!(dis[0].packet, Some(at as u64));
        let d = int(dis[0], "delta_ms");
        assert!((-171..=-169).contains(&d), "{d}");
        assert_none(&out, Indicator::PcrAccuracy);
        assert_none(&out, Indicator::PcrRepetition);
    }

    #[test]
    fn pcr_jump_gives_no_accuracy_error() {
        let (_, mut p) = mux(4.0);
        let a1 = jump(&mut p, 30, 500 * MS);
        let a2 = jump(&mut p, 60, -200 * MS);
        let a3 = jump(&mut p, 90, 1_000 * MS);
        p[a3][5] |= 0x80;
        let (out, a) = run(&p, TrConfig::default());
        assert_none(&out, Indicator::PcrAccuracy);
        let dis: Vec<u64> = occ(&out, Indicator::PcrDiscontinuity)
            .iter()
            .map(|m| m.packet.unwrap())
            .collect();
        assert_eq!(dis, [a1 as u64, a2 as u64]);
        assert_ne!(
            state(&a, Indicator::PcrAccuracy, VIDEO),
            Some(IndicatorState::Warning)
        );
    }

    #[ma_trace::covers("TS.TR2.PCRACC.01", "RPT.ARRIVAL.01")]
    #[test]
    fn pcr_off_by_600ns_is_an_error_400ns_is_not() {
        let (_, mut p) = mux(2.0);
        let k = pcrs(&p, VIDEO)[30];
        shift_pcr(&mut p[k], 16);
        let (out, a) = run(&p, TrConfig::default());
        let acc = occ(&out, Indicator::PcrAccuracy);
        assert_eq!(acc.len(), 1, "{acc:?}");
        let m = acc[0];
        assert_eq!(m.id, "tr-pcr-accuracy");
        // 2.4 : PCR en fonction de l'offset, sans heure d'arrivée.
        assert_eq!(m.arrival_source, None);
        assert_eq!(m.packet, Some(k as u64));
        assert_eq!(m.offset, Some(k as u64 * 188));
        assert_eq!(m.pid, Some(VIDEO));
        assert!(m.arrival.is_some());
        let e = int(m, "error_ns");
        assert!((580..=600).contains(&e), "{e}");
        assert_none(&out, Indicator::PcrDiscontinuity);
        assert_eq!(
            state(&a, Indicator::PcrAccuracy, VIDEO),
            Some(IndicatorState::Warning)
        );
        // −16 ticks : erreur négative.
        let (_, mut p) = mux(2.0);
        shift_pcr(&mut p[k], -16);
        let (out, _) = run(&p, TrConfig::default());
        let e = int(occ(&out, Indicator::PcrAccuracy)[0], "error_ns");
        assert!((-600..=-580).contains(&e), "{e}");
        // +11 ticks (407 ns) : rien.
        let (_, mut p) = mux(2.0);
        shift_pcr(&mut p[k], 11);
        let (out, a) = run(&p, TrConfig::default());
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(
            state(&a, Indicator::PcrAccuracy, VIDEO),
            Some(IndicatorState::Correct)
        );
    }

    #[ma_trace::covers("TS.TR.CFG.01")]
    #[test]
    fn accuracy_threshold_is_configurable() {
        let (_, mut p) = mux(2.0);
        let k = pcrs(&p, VIDEO)[30];
        shift_pcr(&mut p[k], 11);
        let cfg = TrConfig {
            pcr_accuracy_ns: 300,
            ..TrConfig::default()
        };
        let (out, _) = run(&p, cfg);
        let acc = occ(&out, Indicator::PcrAccuracy);
        assert_eq!(acc.len(), 1, "{acc:?}");
        assert_eq!(acc[0].packet, Some(k as u64));
        let e = int(acc[0], "error_ns");
        assert!((395..=415).contains(&e), "{e}");
    }

    #[test]
    fn lost_packet_gives_at_most_a_few_accuracy_results() {
        let (_, p) = mux(3.0);
        let (out, _) = run(&p, TrConfig::default());
        assert_none(&out, Indicator::PcrAccuracy);
        // Un paquet nul supprimé au milieu : les octets qui suivent avancent de 188.
        let mut p = p;
        let r = (4_000..p.len()).find(|&i| pid(&p[i]) == NULL).unwrap();
        p.remove(r);
        let list = pcrs(&p, VIDEO);
        let j = list.iter().position(|&i| i >= r).unwrap();
        let (lo, hi) = (list[j - 8] as u64, list[j + 8] as u64);
        let (out, _) = run(&p, TrConfig::default());
        let acc = occ(&out, Indicator::PcrAccuracy);
        assert!(acc.len() <= 4, "{acc:?}");
        for m in acc {
            let at = m.packet.unwrap();
            assert!((lo..=hi).contains(&at), "{at} hors de [{lo}, {hi}]");
        }
    }

    #[test]
    fn vbr_mux_is_not_evaluable_with_mean_rate() {
        let m = SynthMux::builder()
            .seconds(4.0)
            .bursts(Duration::from_millis(200), 2)
            .build();
        let (out, mut a) = run(&m.packets(), TrConfig::default());
        assert_none(&out, Indicator::PcrAccuracy);
        assert_eq!(
            state(&a, Indicator::PcrAccuracy, VIDEO),
            Some(IndicatorState::NotEvaluable)
        );
        let vbr = infos(&out, "tr-pcr-accuracy-vbr");
        assert_eq!(vbr.len(), 1, "{out:?}");
        assert_eq!(vbr[0].pid, Some(VIDEO));
        assert!(vbr[0].offset.is_some());
        let row = a
            .states()
            .into_iter()
            .find(|r| r.indicator == Indicator::PcrAccuracy && r.pid == Some(VIDEO))
            .unwrap();
        assert!(row.mean_bps.is_some(), "{row:?}");
        let info = a.take_pcr_info();
        assert!(!info.is_empty());
        assert!(a.take_pcr_info().is_empty(), "relevé déjà fait");
    }

    #[test]
    fn mean_rate_of_a_cbr_mux() {
        let (m, p) = mux(3.0);
        let (out, mut a) = run(&p, TrConfig::default());
        assert!(out.is_empty(), "{out:?}");
        let rate = m.muxrate() as f64;
        let row = a
            .states()
            .into_iter()
            .find(|r| r.indicator == Indicator::PcrAccuracy && r.pid == Some(VIDEO))
            .unwrap();
        let bps = row.mean_bps.expect("débit moyen") as f64;
        assert!((bps / rate - 1.0).abs() <= 0.001, "{bps}");
        let info = a.take_pcr_info();
        // 3 s de tranches de 100 ms, moins celles d'avant l'horloge.
        assert!(info.len() >= 25, "{}", info.len());
        let mut slices: Vec<i64> = info.iter().map(|r| r.slice).collect();
        slices.dedup();
        assert_eq!(slices.len(), info.len(), "une ligne par tranche");
        for r in &info {
            assert_eq!(r.pid, VIDEO);
            assert!(r.pcrs > 0);
            assert!((r.mean_bps as f64 / rate - 1.0).abs() <= 0.001, "{r:?}");
            assert!(r.dev_min_ns >= -50 && r.dev_max_ns <= 50, "{r:?}");
            assert!(r.dev_min_ns <= r.dev_max_ns);
        }
        let judged: u64 = info.iter().map(|r| u64::from(r.pcrs)).sum();
        assert!((90..=100).contains(&judged), "{judged}");
    }

    /// Multiplex à deux programmes : 0x100 porte le PCR toutes les 30 ms (référence de
    /// l'horloge d'arrivée), 0x200 un PCR sur cinq, soit toutes les 150 ms.
    fn sparse_second_program() -> (SynthMux, Vec<[u8; 188]>) {
        let m = SynthMux::builder()
            .seconds(3.0)
            .program(SynthProgram::standard(1, 0x1000, VIDEO, AUDIO, 1_500_000))
            .program(SynthProgram::standard(2, 0x1001, 0x200, 0x201, 1_500_000))
            .build();
        let mut p = m.packets();
        for (n, i) in pcrs(&p, 0x200).into_iter().enumerate() {
            if n % 5 != 0 {
                p[i][5] &= !0x10;
            }
        }
        (m, p)
    }

    #[test]
    fn sparse_pcr_still_gives_the_mean_rate() {
        // PCR toutes les 150 ms, réglages par défaut : 2.3a et 2.3b à chaque intervalle, 2.4
        // non évaluable, mais l'horloge (programme 1) montre des PCR réguliers : la mesure
        // informative continue.
        let (m, p) = sparse_second_program();
        let (out, mut a) = run(&p, TrConfig::default());
        let of = |ind| {
            occ(&out, ind)
                .into_iter()
                .filter(|m| m.pid == Some(0x200))
                .count()
        };
        assert!(of(Indicator::PcrRepetition) >= 15, "{out:?}");
        assert!(of(Indicator::PcrDiscontinuity) >= 15, "{out:?}");
        assert_eq!(of(Indicator::PcrAccuracy), 0);
        let rate = m.muxrate() as f64;
        let row = a
            .states()
            .into_iter()
            .find(|r| r.indicator == Indicator::PcrAccuracy && r.pid == Some(0x200))
            .unwrap();
        assert_eq!(row.state, IndicatorState::NotEvaluable);
        let bps = row.mean_bps.expect("débit moyen") as f64;
        assert!((bps / rate - 1.0).abs() <= 0.001, "{bps}");
        let info: Vec<_> = a
            .take_pcr_info()
            .into_iter()
            .filter(|r| r.pid == 0x200)
            .collect();
        assert!(info.len() >= 15, "{info:?}");
        for r in &info {
            assert!((r.mean_bps as f64 / rate - 1.0).abs() <= 0.001, "{r:?}");
            assert!(r.dev_min_ns >= -50 && r.dev_max_ns <= 50, "{r:?}");
        }
    }

    #[test]
    fn jump_with_clock_restarts_the_mean_line() {
        // Saut de +500 ms au PCR 60 (horloge d'arrivée établie) : la droite repart, `mean_bps`
        // est effacé au saut puis rétabli ; les tranches d'après le saut gardent des écarts
        // nuls (pas de droite faussée par le saut).
        let (_, mut p) = mux(4.0);
        let at = jump(&mut p, 60, 500 * MS) as u64;
        let (_, mut a) = run(&p, TrConfig::default());
        let info = a.take_pcr_info();
        assert!(!info.is_empty());
        for r in &info {
            assert!(r.dev_min_ns >= -50 && r.dev_max_ns <= 50, "{r:?}");
        }
        let row = a
            .states()
            .into_iter()
            .find(|r| r.indicator == Indicator::PcrAccuracy && r.pid == Some(VIDEO))
            .unwrap();
        assert!(row.mean_bps.is_some());
        // Arrêté au PCR du saut : effacé.
        let (_, a) = run(&p[..=at as usize], TrConfig::default());
        let row = a
            .states()
            .into_iter()
            .find(|r| r.indicator == Indicator::PcrAccuracy && r.pid == Some(VIDEO))
            .unwrap();
        assert_eq!(row.mean_bps, None);
    }

    #[test]
    fn jump_restarts_the_mean_line_without_stale_rate() {
        // Après un saut de 500 ms (2.3b), la droite repart : le débit d'avant n'est pas gardé,
        // puis il revient avec la nouvelle droite.
        let (_, mut p) = mux(4.0);
        let final_pcr = pcrs(&p, VIDEO).len() - 1;
        jump(&mut p, final_pcr, 500 * MS);
        let (_, a) = run(&p, TrConfig::default());
        let row = a
            .states()
            .into_iter()
            .find(|r| r.indicator == Indicator::PcrAccuracy && r.pid == Some(VIDEO))
            .unwrap();
        assert_eq!(row.mean_bps, None);
        let (_, mut p) = mux(4.0);
        jump(&mut p, final_pcr - 2, 500 * MS);
        let (_, a) = run(&p, TrConfig::default());
        let row = a
            .states()
            .into_iter()
            .find(|r| r.indicator == Indicator::PcrAccuracy && r.pid == Some(VIDEO))
            .unwrap();
        assert!(row.mean_bps.is_some());
    }

    #[test]
    fn informative_deviation_is_never_an_occurrence() {
        // Débit qui dérive de 2 000 ppm par minute (il baisse : chaque PCR arrive après la
        // droite de la minute, écart positif) : localement constant, loin de la droite.
        let m = SynthMux::builder()
            .seconds(60.0)
            .drift_ppm_per_minute(-2_000)
            .build();
        let (out, mut a) = run(&m.packets(), TrConfig::default());
        assert_none(&out, Indicator::PcrAccuracy);
        assert_eq!(
            state(&a, Indicator::PcrAccuracy, VIDEO),
            Some(IndicatorState::Correct)
        );
        let info = a.take_pcr_info();
        let worst = info.iter().map(|r| r.dev_max_ns).max().unwrap();
        assert!(worst > 500, "{worst}");
        // Ordre de grandeur : la courbure sur une minute, ≈ 10 ms.
        assert!(worst > 5_000_000, "{worst}");
    }

    #[test]
    fn repetition_after_cc_error_links_to_it() {
        let (m, mut p) = mux(2.0);
        let list = pcrs(&p, VIDEO);
        let removed = list[30];
        p[removed] = ma_ts::testutil::packet(NULL, false, 0, None, &[]);
        let (out, _) = run(&p, TrConfig::default());
        let cc = occ(&out, Indicator::Continuity);
        assert_eq!(cc.len(), 1, "{cc:?}");
        let q = cc[0].packet.unwrap();
        assert_eq!(
            q,
            of_pid(&p, VIDEO)
                .into_iter()
                .find(|&i| i > removed)
                .unwrap() as u64
        );
        let rep = occ(&out, Indicator::PcrRepetition);
        assert_eq!(rep.len(), 1, "{rep:?}");
        let since = list[29] as u64;
        assert_eq!(uint(rep[0], "since_packet"), since);
        assert_eq!(rep[0].packet, Some(first_after(&m, since, 40 * MS)));
        assert_eq!(
            rep[0].cause,
            Some(Cause::indicator(Indicator::Continuity, q))
        );
        assert_none(&out, Indicator::PcrDiscontinuity);
        assert_none(&out, Indicator::PcrAccuracy);
    }

    #[test]
    fn discontinuity_and_accuracy_after_cc_error_link_to_it() {
        // Le paquet vidéo qui précède le PCR décalé (+16 ticks, saut de 500 ms) est retiré :
        // 1.4 sur le paquet du PCR, dans [PCR précédent, PCR courant].
        let (_, mut p) = mux(2.0);
        let list = pcrs(&p, VIDEO);
        let k = list[30];
        let before = of_pid(&p, VIDEO).into_iter().rfind(|&i| i < k).unwrap();
        p[before] = ma_ts::testutil::packet(NULL, false, 0, None, &[]);
        shift_pcr(&mut p[k], 16);
        let (out, _) = run(&p, TrConfig::default());
        let cause = Some(Cause::indicator(Indicator::Continuity, k as u64));
        let acc = occ(&out, Indicator::PcrAccuracy);
        assert_eq!(acc.len(), 1, "{acc:?}");
        assert_eq!(acc[0].cause, cause);
        let (_, mut p) = mux(2.0);
        p[before] = ma_ts::testutil::packet(NULL, false, 0, None, &[]);
        jump(&mut p, 30, 500 * MS);
        let (out, _) = run(&p, TrConfig::default());
        let dis = occ(&out, Indicator::PcrDiscontinuity);
        assert_eq!(dis.len(), 1, "{dis:?}");
        assert_eq!(dis[0].cause, cause);
    }

    #[test]
    fn pcr_wrap_is_not_a_discontinuity() {
        // Bouclage du PCR à 1 s.
        let m = SynthMux::builder()
            .pcr_origin(WRAP - 27_000_000)
            .seconds(2.0)
            .build();
        let p = m.packets();
        let values: Vec<u64> = pcrs(&p, VIDEO)
            .into_iter()
            .map(|i| pcr_of(&p[i]).unwrap())
            .collect();
        assert!(values.windows(2).any(|w| w[1] < w[0]), "pas de bouclage");
        let (out, a) = run(&p, TrConfig::default());
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(
            state(&a, Indicator::PcrAccuracy, VIDEO),
            Some(IndicatorState::Correct)
        );
    }

    /// Les indicateurs liés à l'horloge, plus 2.3b.
    const TIMED: [Indicator; 7] = [
        Indicator::Pat,
        Indicator::Pmt,
        Indicator::PidMissing,
        Indicator::PcrRepetition,
        Indicator::PcrDiscontinuity,
        Indicator::PcrAccuracy,
        Indicator::Pts,
    ];

    fn assert_not_evaluable(out: &[TrOutput], a: &TrAnalyzer) {
        assert_eq!(infos(out, "tr-no-timebase").len(), 1, "{out:?}");
        for i in TIMED {
            assert_none(out, i);
            let rows: Vec<_> = a
                .states()
                .into_iter()
                .filter(|r| r.indicator == i)
                .collect();
            assert!(!rows.is_empty(), "{i:?} sans ligne");
            for r in rows {
                assert_eq!(r.state, IndicatorState::NotEvaluable, "{r:?}");
            }
        }
    }

    #[test]
    fn no_pcr_marks_timed_indicators_not_evaluable() {
        // Programme sans PCR (PCR_PID = 0x1FFF).
        let mut prog = SynthProgram::standard(1, 0x1000, VIDEO, AUDIO, 2_000_000);
        prog.pcr_pid = None;
        let m = SynthMux::builder().program(prog).build();
        let (out, mut a) = run(&m.packets(), TrConfig::default());
        assert_not_evaluable(&out, &a);
        assert!(a.take_pcr_info().is_empty());
        // PCR_PID annoncé mais vide : tous les PCR retirés.
        let (_, mut p) = mux(2.0);
        for i in pcrs(&p, VIDEO) {
            p[i][5] &= !0x10;
        }
        let (out, a) = run(&p, TrConfig::default());
        assert_not_evaluable(&out, &a);
        // C14 : 2.3b compare des valeurs ; il reste évalué sans horloge dès deux PCR. Deux PCR
        // seulement (après la première PMT), un seul intervalle, trop peu pour l'horloge :
        // 2.3b correct, 2.3a et 2.4 non évaluables.
        let (_, mut p) = mux(2.0);
        let list = pcrs(&p, VIDEO);
        for &i in list.iter().take(1).chain(&list[3..]) {
            p[i][5] &= !0x10;
        }
        let (out, a) = run(&p, TrConfig::default());
        assert_eq!(infos(&out, "tr-no-timebase").len(), 1, "{out:?}");
        assert_eq!(
            state(&a, Indicator::PcrDiscontinuity, VIDEO),
            Some(IndicatorState::Correct)
        );
        for i in [Indicator::PcrRepetition, Indicator::PcrAccuracy] {
            assert_eq!(
                state(&a, i, VIDEO),
                Some(IndicatorState::NotEvaluable),
                "{i:?}"
            );
        }
        // Et un saut entre ces deux PCR reste une erreur 2.3b.
        shift_pcr(&mut p[list[2]], 500 * MS);
        let (out, _) = run(&p, TrConfig::default());
        assert_eq!(occ(&out, Indicator::PcrDiscontinuity).len(), 1, "{out:?}");
    }

    /// Report de la revue finale (I3) : MPTS dont le programme 1 porte le PCR toutes les 15 ms
    /// (base de temps), et dont le PID de PCR du programme 2 (0x200) est présent mais sans aucun
    /// PCR pendant 4 s : un 2.3a « aucun PCR depuis la PMT », un seul, cité depuis la première PMT
    /// qui le déclare ; 2.3b et 2.4 restent « non évaluables » sur 0x200.
    #[ma_trace::covers("RPT.ARRIVAL.01")]
    #[test]
    fn declared_pcr_pid_without_any_pcr_is_a_repetition_error() {
        let m = SynthMux::builder()
            .seconds(4.0)
            .pcr_period(Duration::from_millis(15))
            .program(SynthProgram::standard(1, 0x1000, VIDEO, AUDIO, 1_500_000))
            .program(SynthProgram::standard(2, 0x1001, 0x200, 0x201, 1_500_000))
            .build();
        let mut p = m.packets();
        for i in pcrs(&p, 0x200) {
            p[i][5] &= !0x10;
        }
        let (out, a) = run(&p, TrConfig::default());
        let rep: Vec<_> = occ(&out, Indicator::PcrRepetition)
            .into_iter()
            .filter(|m| m.pid == Some(0x200))
            .collect();
        assert_eq!(rep.len(), 1, "{rep:?}");
        assert_eq!(rep[0].id, "tr-pcr-absent");
        assert_eq!(rep[0].arrival_source, Some(ArrivalSource::Estimated));
        let since = uint(rep[0], "since_packet");
        let pmt = (0..p.len())
            .find(|&i| u16::from(p[i][1] & 0x1F) << 8 | u16::from(p[i][2]) == 0x1001)
            .expect("PMT du programme 2") as u64;
        assert_eq!(since, pmt);
        let packet = rep[0].packet.unwrap();
        // Compteur parti de la PMT, ou de la première arrivée si la PMT la précède (horloge
        // établie au second PCR de 0x100) : signalé dans les 100 premières ms.
        let late = m.arrival(packet) - m.arrival(since);
        assert!(late > 40 * MS && late <= 100 * MS, "{late}");
        assert_eq!(
            state(&a, Indicator::PcrRepetition, 0x200),
            Some(IndicatorState::Warning)
        );
        for i in [Indicator::PcrDiscontinuity, Indicator::PcrAccuracy] {
            assert_eq!(
                state(&a, i, 0x200),
                Some(IndicatorState::NotEvaluable),
                "{i:?}"
            );
        }
        // Programme 1 intact.
        assert!(
            occ(&out, Indicator::PcrRepetition)
                .iter()
                .all(|m| m.pid == Some(0x200))
        );
    }

    #[test]
    fn pcr_moves_to_the_new_pcr_pid() {
        // PMT v1 à 1 s : le PCR passe sur un PID dédié 0x1FF. 2.3a et 2.4 suivent ce PID.
        let mut v1 = SynthProgram::standard(1, 0x1000, VIDEO, AUDIO, 2_000_000);
        v1.pmt_version = 1;
        v1.pcr_pid = Some(0x1FF);
        let m = SynthMux::builder()
            .seconds(4.0)
            .change_program_at(2.0, v1)
            .build();
        let (out, a) = run(&m.packets(), TrConfig::default());
        assert!(out.is_empty(), "{out:?}");
        for pid in [VIDEO, 0x1FF] {
            assert_eq!(
                state(&a, Indicator::PcrRepetition, pid),
                Some(IndicatorState::Correct),
                "{pid:#x}"
            );
        }
        assert_eq!(
            state(&a, Indicator::PcrAccuracy, 0x1FF),
            Some(IndicatorState::Correct)
        );
    }

    #[test]
    fn disabled_pcr_indicators_are_not_checked() {
        let (_, mut p) = mux(2.0);
        let list = pcrs(&p, VIDEO);
        p[list[10]][5] &= !0x10;
        shift_pcr(&mut p[list[30]], 16);
        jump(&mut p, 45, 500 * MS);
        for i in [
            Indicator::PcrRepetition,
            Indicator::PcrDiscontinuity,
            Indicator::PcrAccuracy,
        ] {
            let (all, _) = run(&p, TrConfig::default());
            assert_eq!(occ(&all, i).len(), 1, "{i:?} : {all:?}");
            let (out, mut a) = run(&p, TrConfig::default().with(i, false));
            assert_none(&out, i);
            let rows: Vec<_> = a
                .states()
                .into_iter()
                .filter(|r| r.indicator == i)
                .collect();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].state, IndicatorState::Disabled);
            assert_eq!(rows[0].pid, None);
            if i == Indicator::PcrAccuracy {
                assert!(a.take_pcr_info().is_empty());
            }
        }
    }

    // --- Coût et mémoire : contrôles nourris directement, sans analyseur. ---

    /// Créneau de déclaration des tests directs (avant toute arrivée).
    const SLOT0: Slot = Slot {
        offset: 0,
        index: 0,
        arrival: None,
    };

    fn checks(cfg: &TrConfig) -> (PcrChecks, Programs) {
        let mut c = PcrChecks::new(cfg);
        let programs = Programs::new();
        let mut out = Vec::new();
        c.watch(VIDEO, true, SLOT0, &programs, &mut out);
        (c, programs)
    }

    /// PCR `n` du PID, toutes les `period` ticks, débit constant de 4 Mb/s (arrivée = PCR).
    fn feed(c: &mut PcrChecks, programs: &Programs, pid: u16, n: u64, period: i64) {
        let mut out = Vec::new();
        let t = n as i64 * period;
        let offset = (t as u64) * 4_000_000 / 8 / 27_000_000;
        let slot = Slot {
            offset,
            index: offset / 188,
            arrival: Some(t),
        };
        c.tick(slot, programs, &mut out);
        let af = AdaptationField {
            discontinuity: false,
            random_access: false,
            pcr: Some(ma_core::Pcr {
                base: (t as u64 / 300) % (1 << 33),
                ext: (t as u64 % 300) as u16,
            }),
        };
        c.packet(slot, pid, Some(af), programs, &mut out);
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn memory_is_constant_per_pid() {
        // 1 h synthétique, un PCR par milliseconde.
        let (mut c, programs) = checks(&TrConfig::default());
        let mut max_window = 0;
        for n in 0..3_600_000u64 {
            feed(&mut c, &programs, VIDEO, n, MS);
            if n % 1_000 == 0 {
                let (ring, window) = c.footprint(VIDEO);
                assert!(ring <= 2 * ACCURACY_HALF_WINDOW + 1, "{ring}");
                max_window = max_window.max(window);
            }
            if n % 100_000 == 0 {
                c.take_info();
            }
        }
        assert!(max_window <= 6_000, "{max_window}");
        assert!(max_window >= 5_900, "{max_window}");
    }

    #[test]
    fn pcr_cost_does_not_depend_on_history_or_pid_count() {
        // Pas de travail par PCR : les mêmes au début, après 10 min, et avec 4 000 PID de PCR
        // (2.3a, dont les échéances sont celles des tables, n'est pas compté ici).
        let (mut c, programs) = checks(&TrConfig::default().with(Indicator::PcrRepetition, false));
        let per_pcr = |c: &mut PcrChecks, from: u64| {
            let before = c.steps;
            for n in from..from + 1_000 {
                feed(c, &programs, VIDEO, n, 10 * MS);
            }
            c.steps - before
        };
        for n in 0..2_000 {
            feed(&mut c, &programs, VIDEO, n, 10 * MS);
        }
        let early = per_pcr(&mut c, 2_000);
        for n in 3_000..60_000 {
            feed(&mut c, &programs, VIDEO, n, 10 * MS);
        }
        let late = per_pcr(&mut c, 60_000);
        assert!(late <= early + early / 50, "{early} puis {late}");
        let mut out = Vec::new();
        let crowd = 0x200..0x200 + 4_000u16;
        for p in crowd.clone() {
            c.watch(p, true, SLOT0, &programs, &mut out);
        }
        for n in 61_000..61_040 {
            for p in crowd.clone() {
                feed(&mut c, &programs, p, n, 10 * MS);
            }
            feed(&mut c, &programs, VIDEO, n, 10 * MS);
        }
        let crowded = per_pcr(&mut c, 61_040);
        assert!(crowded <= early + early / 50, "{early} puis {crowded}");
    }

    #[test]
    fn hostile_pcr_values_never_panic() {
        // Valeurs extrêmes : sauts d'un demi-cycle, offsets immenses, décalages en rafale.
        let (mut c, programs) = checks(&TrConfig::default());
        let mut out = Vec::new();
        let mut v: u64 = 0;
        for n in 0..5_000u64 {
            v = (v + [1, WRAP / 2, WRAP / 2 + 1, 2_700_000, 27_000][(n % 5) as usize]) % WRAP;
            let slot = Slot {
                offset: n.wrapping_mul(0x0FFF_FFFF_FFFF),
                index: n,
                arrival: Some(n as i64 * 1_000),
            };
            c.tick(slot, &programs, &mut out);
            let af = AdaptationField {
                discontinuity: n % 7 == 0,
                random_access: false,
                pcr: Some(ma_core::Pcr {
                    base: v / 300,
                    ext: (v % 300) as u16,
                }),
            };
            c.packet(slot, VIDEO, Some(af), &programs, &mut out);
        }
        c.finish(&programs, &mut out);
        let _ = c.take_info();
        let mut rows = Vec::new();
        c.rows(&programs, &mut rows);
        assert!(!rows.is_empty());
    }

    #[test]
    fn subtitles_only_program_still_checks_its_pcr() {
        // PID de PCR dédié (paquets à champ d'adaptation seul) : contrôlé comme les autres.
        let prog = SynthProgram {
            number: 1,
            pmt_pid: 0x1000,
            pcr_pid: Some(0x1FF),
            pmt_version: 0,
            streams: vec![SynthStream {
                pid: 0x102,
                kind: SynthKind::Subtitles {
                    period: Duration::from_millis(500),
                },
            }],
        };
        let m = SynthMux::builder().program(prog).build();
        let (out, a) = run(&m.packets(), TrConfig::default());
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(
            state(&a, Indicator::PcrAccuracy, 0x1FF),
            Some(IndicatorState::Correct)
        );
    }

    /// Report de T9 (m5) : la droite de la minute reçoit des coordonnées extrêmes (offsets
    /// espacés de 2⁴¹ et plus, PCR déroulés aux bornes de i64, reculs) ; avec les contrôles de
    /// débordement (tests, fuzzing), aucune somme ne doit paniquer.
    #[test]
    fn mean_line_survives_extreme_coordinates() {
        let mut steps = 0;
        for width in [1, MAX_BUCKET_TICKS] {
            let mut line = MeanLine::new(width);
            let mut offset = 0u64;
            for k in 0..400u64 {
                let y = match k % 5 {
                    0 => i64::MAX - k as i64,
                    1 => i64::MIN + k as i64,
                    2 => 0,
                    3 => (k as i64) << 50,
                    _ => -((k as i64) << 50),
                };
                offset = offset.wrapping_add(1 << (41 + k % 22));
                let (x, dy) = line.add(offset, y, &mut steps);
                if let Some(l) = line.line() {
                    let _ = l.deviation(x, dy);
                    let _ = l.bps();
                }
            }
        }
    }

    /// Débit variable (phases ×3 toutes les 200 ms), un PCR toutes les 35 ms : l'arrivée
    /// extrapolée au débit de l'intervalle précédent dépasse l'échéance de 40 ms dans les
    /// intervalles rapides, mais chaque ΔPCR vaut 35 ms : aucun 2.3a (candidates démenties).
    #[test]
    fn extrapolation_overshoot_is_not_a_repetition_error() {
        let m = SynthMux::builder()
            .seconds(4.0)
            .pcr_period(Duration::from_millis(35))
            .bursts(Duration::from_millis(200), 3)
            .build();
        let (out, _) = run(&m.packets(), TrConfig::default());
        assert_none(&out, Indicator::PcrRepetition);
    }

    /// Même débit variable, un PCR toutes les 80 ms : chaque intervalle évalué donne un 2.3a, au
    /// paquet du PCR précédent (`since_packet`), qu'une candidate ait été vue ou non.
    #[test]
    fn every_80ms_vbr_interval_is_a_repetition_error() {
        let m = SynthMux::builder()
            .seconds(4.0)
            .pcr_period(Duration::from_millis(80))
            .bursts(Duration::from_millis(200), 3)
            .build();
        let p = m.packets();
        let (out, _) = run(&p, TrConfig::default());
        let since: Vec<u64> = occ(&out, Indicator::PcrRepetition)
            .iter()
            .map(|m| match param(m, "since_packet") {
                Some(Param::UInt(v)) => v,
                other => panic!("{other:?}"),
            })
            .collect();
        let carriers: Vec<u64> = pcrs(&p, VIDEO).iter().map(|&i| i as u64).collect();
        // Tous les PCR sauf les deux premiers (avant la base de temps) et le dernier (fin).
        let want: Vec<u64> = carriers[2..carriers.len() - 1].to_vec();
        for w in &want {
            assert!(since.contains(w), "PCR {w} sans 2.3a : {since:?}");
        }
        assert!(since.iter().all(|s| carriers.contains(s)), "{since:?}");
        // Un seul 2.3a par trou.
        let mut unique = since.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), since.len(), "{since:?}");
    }

    /// Ruling T13 (constat 3) : multiplex VBR à la main (PCR toutes les 40 ms), un intervalle
    /// « I » à 12 fois les octets (l'arrivée prend 60 ms d'avance et reste au plancher), aussitôt
    /// suivi d'un vrai trou de 120 ms (octets de 120 ms) : l'écart d'arrivée des deux PCR du trou
    /// est nul, mais c'est un 2.3a, au PCR qui précède le trou ; aucun autre.
    #[test]
    fn real_120ms_gap_during_freeze_is_a_repetition_error() {
        use ma_ts::testutil::{AfSpec, packet, pat, pmt, psi_packets};
        let mut p: Vec<[u8; 188]> = Vec::new();
        p.extend(psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0));
        p.extend(psi_packets(
            0x1000,
            &pmt(1, 0, VIDEO, &[], &[(0x1B, VIDEO, &[][..])]),
            0,
        ));
        let (mut cc, mut t) = (0u8, 0u64);
        let mut gap_from = None;
        for k in 0..40usize {
            let af = AfSpec {
                pcr: Some(ma_core::Pcr {
                    base: t / 300,
                    ext: (t % 300) as u16,
                }),
                ..AfSpec::default()
            };
            if k == 11 {
                gap_from = Some(p.len() as u64);
            }
            p.push(packet(VIDEO, false, cc, Some(af), &[0x11; 20]));
            cc = (cc + 1) & 0x0F;
            let (ms, fill) = match k {
                10 => (40, 26 * 12),
                11 => (120, 26 * 3),
                _ => (40, 26),
            };
            p.extend(std::iter::repeat_n(packet(NULL, false, 0, None, &[]), fill));
            t += ms * MS as u64;
        }
        let (out, _) = run(&p, TrConfig::default());
        let rep = occ(&out, Indicator::PcrRepetition);
        assert_eq!(rep.len(), 1, "{rep:?}");
        assert_eq!(uint(rep[0], "since_packet"), gap_from.unwrap());
    }

    /// Ruling T13 (constat 4) : PCR arrêté définitivement ⇒ le 2.3a sort pendant la passe (sans
    /// attendre `finish`), et l'état est « avertissement » (priorité 2) avant la fin.
    #[ma_trace::covers("RPT.ARRIVAL.01")]
    #[test]
    fn stopped_pcr_gives_repetition_error_before_finish() {
        let (_, mut p) = mux(3.0);
        let list = pcrs(&p, VIDEO);
        for &i in &list[30..] {
            p[i][5] &= !0x10;
        }
        let (out, a) = run_open(&p, TrConfig::default());
        let rep = occ(&out, Indicator::PcrRepetition);
        assert_eq!(rep.len(), 1, "{rep:?}");
        assert_eq!(uint(rep[0], "since_packet"), list[29] as u64);
        assert_eq!(rep[0].arrival_source, Some(ArrivalSource::Estimated));
        assert_eq!(
            state(&a, Indicator::PcrRepetition, VIDEO),
            Some(IndicatorState::Warning)
        );
    }

    /// Ruling T13 (tour 2) : un trou de PCR de 180, 330 ou 630 ms suivi d'une reprise donne
    /// exactement un 2.3a (confirmé sans attendre le PCR suivant, que ce PCR ne redonne pas).
    #[test]
    fn long_pcr_gap_gives_exactly_one_repetition_error() {
        for missing in [5usize, 10, 20] {
            let (_, mut p) = mux(3.0);
            let list = pcrs(&p, VIDEO);
            for &i in &list[30..30 + missing] {
                p[i][5] &= !0x10;
            }
            let (out, _) = run(&p, TrConfig::default());
            let rep = occ(&out, Indicator::PcrRepetition);
            assert_eq!(rep.len(), 1, "{missing} PCR retirés : {rep:?}");
            assert_eq!(uint(rep[0], "since_packet"), list[29] as u64);
        }
    }

    /// Ruling T13 (tour 2) : rafale VBR dense mais dans l'hypothèse de l'horloge (image I de 24
    /// fois une P, PCR toutes les 40 ms), sans aucun trou : aucun 2.3a.
    #[test]
    fn dense_vbr_burst_without_gap_is_not_a_repetition_error() {
        use ma_ts::testutil::{AfSpec, packet, pat, pmt, psi_packets};
        let mut p: Vec<[u8; 188]> = Vec::new();
        p.extend(psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0));
        p.extend(psi_packets(
            0x1000,
            &pmt(1, 0, VIDEO, &[], &[(0x1B, VIDEO, &[][..])]),
            0,
        ));
        let (mut cc, mut t) = (0u8, 0u64);
        for k in 0..40usize {
            let af = AfSpec {
                pcr: Some(ma_core::Pcr {
                    base: t / 300,
                    ext: (t % 300) as u16,
                }),
                ..AfSpec::default()
            };
            p.push(packet(VIDEO, false, cc, Some(af), &[0x11; 20]));
            cc = (cc + 1) & 0x0F;
            let fill = if k == 10 { 10 * 24 } else { 10 };
            p.extend(std::iter::repeat_n(packet(NULL, false, 0, None, &[]), fill));
            t += 40 * MS as u64;
        }
        let (out, _) = run(&p, TrConfig::default());
        assert_none(&out, Indicator::PcrRepetition);
    }

    /// Multiplex « temps réel » : à chaque milliseconde `m`, les PCR exacts (`m` ms) des PID
    /// `(pid, période, phase)` dont c'est le tour (sauf `drop(pid, m)`), puis `dens(m)` paquets
    /// nuls. Un programme par PID de PCR (PMT 0x1000 + rang).
    fn rt_mux(
        dur: u64,
        dens: &dyn Fn(u64) -> usize,
        pcrs: &[(u16, u64, u64)],
        drop: &dyn Fn(u16, u64) -> bool,
    ) -> Vec<[u8; 188]> {
        use ma_ts::testutil::{AfSpec, packet, pat, pmt, psi_packets};
        let progs: Vec<(u16, u16)> = (0..pcrs.len())
            .map(|i| (i as u16 + 1, 0x1000 + i as u16))
            .collect();
        let mut p: Vec<[u8; 188]> = psi_packets(0, &pat(1, 0, &progs), 0);
        for (i, x) in pcrs.iter().enumerate() {
            p.extend(psi_packets(
                0x1000 + i as u16,
                &pmt(i as u16 + 1, 0, x.0, &[], &[(0x1B, x.0, &[][..])]),
                0,
            ));
        }
        let mut cc = [0u8; 8];
        for m in 0..dur {
            for (i, &(pid, per, ph)) in pcrs.iter().enumerate() {
                if m >= ph && (m - ph) % per == 0 && !drop(pid, m) {
                    let t = m * MS as u64;
                    let af = AfSpec {
                        pcr: Some(ma_core::Pcr {
                            base: t / 300,
                            ext: (t % 300) as u16,
                        }),
                        ..AfSpec::default()
                    };
                    p.push(packet(pid, false, cc[i], Some(af), &[0x11; 20]));
                    cc[i] = (cc[i] + 1) & 0x0F;
                }
            }
            p.extend(std::iter::repeat_n(
                packet(NULL, false, 0, None, &[]),
                dens(m),
            ));
        }
        p
    }

    fn repetitions_on(out: &[TrOutput], keep: impl Fn(u16) -> bool) -> Vec<(u16, u64)> {
        occ(out, Indicator::PcrRepetition)
            .iter()
            .filter(|m| m.pid.is_some_and(&keep))
            .map(|m| (m.pid.unwrap(), uint(m, "since_packet")))
            .collect()
    }

    /// Ruling T13 (tour 3, b) : référence à 100 ms (0x100), 0x200 à 40 ms, 0x300 à 20 ms, densité
    /// variable (rafales 6× puis 10×) : l'arrivée d'un PID qui n'est pas la référence peut
    /// retarder sur le temps réel, mais sa candidate se confirme par le temps des PCR de
    /// référence : aucun faux 2.3a sur 0x200 ni 0x300 (aucun trou), avant comme après `finish`.
    #[test]
    fn lagging_non_reference_pid_has_no_false_repetition_error() {
        let dens = |m: u64| match m % 1_000 {
            100..200 => 6,
            300..330 => 10,
            _ => 2,
        };
        let p = rt_mux(
            5_000,
            &dens,
            &[(VIDEO, 100, 0), (0x200, 40, 10), (0x300, 20, 0)],
            &|_, _| false,
        );
        let (out, _) = run(&p, TrConfig::default());
        let rep = repetitions_on(&out, |pid| pid != VIDEO);
        assert!(rep.is_empty(), "{rep:?}");
    }

    /// Ruling T13 (tour 3, b) : un vrai trou sur un PID qui n'est pas la référence (0x200 se tait
    /// définitivement à 2 s, la référence continue) : un 2.3a confirmé avant `finish`.
    #[test]
    fn real_gap_on_non_reference_pid_is_confirmed_before_finish() {
        let p = rt_mux(
            3_000,
            &|_| 3,
            &[(VIDEO, 30, 0), (0x200, 40, 10)],
            &|pid, m| pid == 0x200 && m > 2_000,
        );
        let (out, _) = run_open(&p, TrConfig::default());
        let rep = repetitions_on(&out, |pid| pid == 0x200);
        assert_eq!(rep.len(), 1, "{rep:?}");
        let (out, _) = run(&p, TrConfig::default());
        assert_eq!(repetitions_on(&out, |pid| pid == 0x200).len(), 1);
    }

    /// Ruling T13 (tour 3, d) : densité VBR aléatoire (tranches de 10 ms, 1 à 5 fois), PCR à
    /// 40 ms sur deux PID, flux qui finit moins de 40 ms réelles après les derniers PCR : aucun
    /// 2.3a (une candidate en attente n'est confirmée à la fin que si ses octets durent plus que
    /// le seuil au débit médian).
    #[test]
    fn vbr_end_of_stream_is_not_a_repetition_error() {
        for seed in 1..12u64 {
            // Fin à 20 ms au plus : la densité de la fin (10 paquets/ms au plus) reste sous le
            // seuil au débit médian (vers 6 paquets/ms). Au-delà, une fin dense dure plus de 40 ms
            // au débit médian et la règle de fin la compte (limite documentée, rapport T13 §11 :
            // graine 5, fin à 39 ms).
            for end in [1u64, 7, 13, 20] {
                let dens = move |m: u64| -> usize {
                    let mut x = (m / 10)
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(seed.wrapping_mul(1_442_695_040_888_963_407));
                    x ^= x >> 29;
                    (2 * (1 + x % 5)) as usize
                };
                let p = rt_mux(
                    2_000 + end,
                    &dens,
                    &[(VIDEO, 40, 0), (0x200, 40, 0)],
                    &|_, _| false,
                );
                let (out, _) = run(&p, TrConfig::default());
                let rep = repetitions_on(&out, |_| true);
                assert!(rep.is_empty(), "seed {seed}, fin {end} ms : {rep:?}");
            }
        }
    }

    /// Ruling T13 (tour 3, a) : un PCR aberrant très rapide (+1 tick, un paquet plus tard) est
    /// le dernier avant la perte du PCR (aucun autre PID de PCR) : l'arrivée reprend (débit
    /// médian, pas celui de l'intervalle aberrant) et le 2.3a sort avant `finish`.
    #[test]
    fn fast_outlier_as_last_pcr_still_gives_repetition_error() {
        use ma_ts::testutil::{AfSpec, packet, pat, pmt, psi_packets};
        let mut p: Vec<[u8; 188]> = psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0);
        p.extend(psi_packets(
            0x1000,
            &pmt(1, 0, VIDEO, &[], &[(0x1B, VIDEO, &[][..])]),
            0,
        ));
        let (mut cc, mut t) = (0u8, 0u64);
        let pcr_packet = |t: u64, cc: u8| {
            let af = AfSpec {
                pcr: Some(ma_core::Pcr {
                    base: t / 300,
                    ext: (t % 300) as u16,
                }),
                ..AfSpec::default()
            };
            packet(VIDEO, false, cc, Some(af), &[0x11; 20])
        };
        let mut last = 0;
        for k in 0..30u64 {
            p.push(pcr_packet(t, cc));
            cc = (cc + 1) & 0x0F;
            if k == 29 {
                last = p.len() as u64;
                p.push(pcr_packet(t + 1, cc));
                cc = (cc + 1) & 0x0F;
            }
            p.extend(std::iter::repeat_n(packet(NULL, false, 0, None, &[]), 79));
            t += 30 * MS as u64;
        }
        p.extend(std::iter::repeat_n(
            packet(NULL, false, 0, None, &[]),
            80 * 333,
        ));
        let (out, _) = run_open(&p, TrConfig::default());
        let rep = repetitions_on(&out, |pid| pid == VIDEO);
        assert_eq!(rep, vec![(VIDEO, last)]);
    }

    /// Ruling T13 (tour 4, 1) : un seul PCR de la référence (0x100, à 900 ms) porte une valeur
    /// fausse de ±8 à ±60 ms, sans indicateur ; 0x200 (40 ms, phase balayée) n'a aucun trou. Le
    /// temps des PCR de référence, faussé d'autant, ne confirme pas seul une candidate : il faut
    /// aussi l'arrivée. Aucun 2.3a sur 0x200. Sonde `aber` : période 30 ms, −15 ms, phase 12 ms.
    #[test]
    fn aberrant_reference_pcr_gives_no_false_repetition_error_elsewhere() {
        for (rp, shift, phases) in [
            (30u64, -15i64, vec![12u64]),
            (30, -12, (10..20).collect()),
            (30, 12, vec![20, 21]),
            (20, 15, (0..40).step_by(7).collect()),
            (20, -30, (0..40).step_by(7).collect()),
            (30, 30, (0..40).step_by(7).collect()),
            (40, -60, (0..40).step_by(7).collect()),
            (40, 60, (0..40).step_by(7).collect()),
        ] {
            for ph in phases {
                let mut p = rt_mux(
                    3_000,
                    &|_| 3,
                    &[(VIDEO, rp, 0), (0x200, 40, ph)],
                    &|_, _| false,
                );
                let at = pcrs(&p, VIDEO)[30];
                shift_pcr(&mut p[at], shift * MS);
                for (name, out) in [
                    ("avant finish", run_open(&p, TrConfig::default()).0),
                    ("après finish", run(&p, TrConfig::default()).0),
                ] {
                    let rep = repetitions_on(&out, |pid| pid == 0x200);
                    assert!(
                        rep.is_empty(),
                        "période {rp} ms, décalage {shift} ms, phase {ph} ms, {name} : {rep:?}"
                    );
                }
            }
        }
    }

    /// Ruling T13 (tour 4, 1) : la confirmation anticipée d'un autre PID demande aussi
    /// l'arrivée. Un vrai trou de 200 ms sur 0x200 (PCR de 2 000 à 2 160 ms absents), la
    /// référence continue : un 2.3a, sorti avant le PCR de reprise.
    #[test]
    fn real_200ms_gap_on_non_reference_pid_is_confirmed_before_its_next_pcr() {
        let silent = |pid: u16, m: u64| pid == 0x200 && (2_001..2_200).contains(&m);
        let whole = rt_mux(3_000, &|_| 3, &[(VIDEO, 30, 0), (0x200, 40, 0)], &silent);
        let list = pcrs(&whole, 0x200);
        let k = (0..list.len() - 1)
            .max_by_key(|&k| list[k + 1] - list[k])
            .expect("PCR de 0x200");
        // Flux coupé juste avant le PCR de reprise.
        let (out, _) = run_open(&whole[..list[k + 1]], TrConfig::default());
        assert_eq!(
            repetitions_on(&out, |pid| pid == 0x200),
            vec![(0x200, list[k] as u64)]
        );
        let (out, _) = run(&whole, TrConfig::default());
        assert_eq!(
            repetitions_on(&out, |_| true),
            vec![(0x200, list[k] as u64)]
        );
    }

    /// Ruling T13 (tour 4, 2) : 0x200 n'a que deux intervalles valides, dont un aberrant (+1 tick
    /// au paquet suivant), puis tous les PCR sont perdus. Sous trois intervalles, le débit du PID
    /// est leur moyenne (une médiane basse rendrait l'aberrant, et les octets de la fin ne
    /// dureraient rien) : le 2.3a de 0x200 sort à la fin. Sonde `p2`.
    #[ma_trace::covers("RPT.ARRIVAL.01")]
    #[test]
    fn two_intervals_with_an_outlier_still_give_repetition_error_at_the_end() {
        for outlier in [false, true] {
            let silent = |pid: u16, m: u64| match pid {
                0x200 => m != 1_900 && m != 1_940,
                _ => m > 2_000,
            };
            let mut p = rt_mux(5_000, &|_| 3, &[(VIDEO, 30, 0), (0x200, 1, 0)], &silent);
            let mut last = pcrs(&p, 0x200)[1];
            if outlier {
                let mut extra = p[last];
                extra[3] = (extra[3] & 0xF0) | ((extra[3] + 1) & 0x0F);
                shift_pcr(&mut extra, 1);
                last += 1;
                p.insert(last, extra);
            }
            let (out, _) = run(&p, TrConfig::default());
            // Le silence de 0x200 depuis sa PMT (paquet 2) jusqu'à son premier PCR est lui aussi
            // un 2.3a (`tr-pcr-absent`, revue finale I3).
            assert_eq!(
                repetitions_on(&out, |pid| pid == 0x200),
                vec![(0x200, 2), (0x200, last as u64)],
                "aberrant : {outlier}"
            );
            assert_eq!(occ(&out, Indicator::PcrRepetition)[0].id, "tr-pcr-absent");
            // Candidate confirmée à la fin comme à l'échéance : marquée.
            assert!(
                occ(&out, Indicator::PcrRepetition)
                    .iter()
                    .all(|m| m.arrival_source == Some(ArrivalSource::Estimated))
            );
            assert_none(&out, Indicator::Continuity);
        }
    }

    /// `median_rate` : moyenne sous trois intervalles, médiane basse à partir de trois.
    #[test]
    fn median_rate_is_the_mean_below_three_intervals() {
        let rates = |v: &[(i64, u64)]| v.iter().copied().collect::<VecDeque<_>>();
        assert_eq!(median_rate(&rates(&[])), None);
        assert_eq!(median_rate(&rates(&[(40, 120)])), Some((40, 120)));
        assert_eq!(median_rate(&rates(&[(40, 120), (1, 1)])), Some((41, 121)));
        assert_eq!(
            median_rate(&rates(&[(40, 120), (1, 1), (30, 100)])),
            Some((40, 120))
        );
    }
}
