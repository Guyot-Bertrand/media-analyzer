//! Images perdues au milieu du flux : combien, à quels instants, et l'attente qu'il faut pour le dire.
//!
//! - **Preuve.** Rien n'est ajouté sans une perte du PID vidéo (compteur, `transport_error_indicator`)
//!   ou du flux entier (synchronisation, segment perdu), dans une image ou juste après elle, **et** un
//!   écart de DTS que les images reçues ne remplissent pas, ou une rupture d'horloge à cet endroit.
//! - **Segment absent** d'une ressource segmentée : la ligne du segment dit déjà ce qui manque, et l'écart
//!   qui passe par lui ne prouve rien d'autre. Aucune entrée à sa jonction.
//! - **Compte** ([`missing_per`]) : par les DTS, qui suivent l'ordre du flux. L'écart entre les deux images
//!   datées qui entourent la perte, comparé aux derniers écarts lus, tous ramenés à une image. Dès
//!   qu'un champ y est, le compte se fait en champs : une trame en vaut deux.
//! - **Places** ([`places`]) : par les PTS. Les images manquantes sont les places vides de la grille ;
//!   aucune image à venir ne peut en prendre une antérieure à son DTS, d'où l'attente ([`Gate`]).
//! - **Champs** : une AU est un champ quand l'image est codée en deux ; tout est compté en AU. Le champ
//!   perdu d'une image dont l'autre est reçu ne fait pas d'entrée : celui qui est reçu fait l'image à
//!   lui seul ([`ResolvedAu::alone`]), abîmée.
//!
//! - **Paquets embrouillés** : leurs images ne sont pas perdues, mais rien ne dit combien il y en a.
//!   L'écart de DTS qui en contient ne prouve donc rien, même à côté d'une perte.
//! - **Tête** : la fin d'une image coupée par le début de la vidéo fait la 1re entrée. Son DTS est un pas
//!   avant le premier lu. Son PTS reste inconnu, même devant une seule place vide : une image I ou P y
//!   irait, mais une B dont la référence précède la vidéo laisse la même place, celle de la référence, et
//!   rien de ce qui est reçu ne dit laquelle des deux est coupée.
//!
//! La porte rend tout dans l'ordre où elle l'a reçu. Sans perte ni tête, elle ne retient rien.

use std::collections::VecDeque;

use ma_core::{CountDoubt, LostCount, LostWhy, PictureType};
use ma_es::{Field, RapClass};

use crate::index::{ResolvedAu, wrap_diff};
use crate::pes::{EsPos, Head};

/// Entrées ajoutées au plus par vidéo ; au-delà, une par perte.
pub const MAX_LOST_PICTURES: u32 = 20_000;
/// AU retenues au plus.
const MAX_HELD: usize = 64;
/// Une image n'est pas présentée plus de tant d'images après son décodage (plus grand DPB : 16).
const REORDER: i64 = 16;
/// Derniers écarts de DTS gardés.
const STEPS: usize = 16;
/// Écarts qu'il faut pour dire la cadence fixe.
const FIXED: usize = 4;
/// PTS lus gardés devant une perte.
const RECENT: usize = 32;
/// Au-delà (10 s), le nombre d'images perdues est dit approché.
const LONG: i64 = 900_000;
/// Ruptures d'horloge, et pertes du flux entier, gardées au plus.
const MAX_MARKS: usize = 64;
const MASK_33: i64 = (1 << 33) - 1;

/// Images qui manquent dans un écart de DTS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Missing {
    /// Aucune, ou rien ne le prouve.
    None,
    Exactly(u32),
    About(u32),
    /// Au moins une, ou une rupture d'horloge.
    Unknown(CountDoubt),
}

impl Missing {
    /// Le même compte en images, fait en champs. Un champ de trop : il n'est pas sûr.
    fn of_fields(self) -> Missing {
        match self {
            Missing::Exactly(n) if n % 2 == 0 => Missing::Exactly(n / 2),
            Missing::Exactly(_) => Missing::Unknown(CountDoubt::VariableRate),
            Missing::About(n) => Missing::About(n.div_ceil(2)),
            other => other,
        }
    }
}

fn at_most_u32(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Médiane, et `true` si chaque écart en est à moins d'un huitième. `None` sans écart.
fn median(steps: &[i64]) -> Option<(i64, bool)> {
    let mut sorted = steps.to_vec();
    sorted.sort_unstable();
    let m = *sorted.get(sorted.len() / 2)?;
    let even = sorted.iter().all(|s| (s - m).abs().saturating_mul(8) < m);
    (m > 0).then_some((m, even))
}

/// Compte les images qui manquent dans `interval`.
///
/// `steps` : derniers écarts de DTS par image (16 au plus, positifs) ; `interval` : entre les deux images
/// datées qui entourent la perte ; `known` : images reçues entre elles ; `broken` : rupture d'horloge à
/// l'endroit de la perte.
///
/// `known` et le compte rendu sont en `per` parts d'image : 1, ou 2 pour des champs.
fn missing_per(per: i64, steps: &[i64], interval: i64, known: u32, broken: bool) -> Missing {
    if broken || interval < 0 {
        return Missing::Unknown(CountDoubt::ClockBreak);
    }
    let known = i64::from(known);
    let Some((mid, even)) = median(steps) else {
        return Missing::None;
    };
    let long = interval > LONG;
    let interval = interval.saturating_mul(per);
    if long {
        let n = interval / mid - 1 - known;
        return if n > 0 {
            Missing::About(at_most_u32(n))
        } else {
            Missing::None
        };
    }
    if steps.len() >= FIXED && even {
        // Pas moyen = `sum / len`, sans division : l'arrondi se cumulerait sur une longue perte.
        let len = i64::try_from(steps.len()).unwrap_or(1);
        let sum: i64 = steps.iter().sum();
        let scaled = interval * len;
        let n = (2 * scaled + sum) / (2 * sum);
        return if n - 1 <= known {
            Missing::None
        } else if (scaled - n * sum).abs() * 4 > sum {
            Missing::Unknown(CountDoubt::VariableRate)
        } else {
            Missing::Exactly(at_most_u32(n - 1 - known))
        };
    }
    let (Some(&min), Some(&max)) = (steps.iter().min(), steps.iter().max()) else {
        return Missing::None;
    };
    // Un huitième de marge : 1 501 et 1 502 sont la même durée, arrondie à 90 kHz.
    let fewest = (interval - max / 8 + max - 1).div_euclid(max);
    let most = (interval + min / 8) / min.max(1);
    if fewest - 1 <= known {
        Missing::None
    } else if fewest == most {
        Missing::Exactly(at_most_u32(fewest - 1 - known))
    } else {
        let mut durations = steps.to_vec();
        durations.sort_unstable();
        durations.dedup();
        Missing::Unknown(if durations.len() == 2 {
            CountDoubt::UnequalDurations
        } else {
            CountDoubt::VariableRate
        })
    }
}

/// Places vides entre les PTS de `seen`, à partir de `first_dts`, sur la grille de pas `step` ; `None` si
/// un écart n'est pas sur la grille, ou s'il y en a plus de `most`.
fn holes(seen: &[i64], first_dts: i64, step: i64, most: usize) -> Option<Vec<i64>> {
    if step <= 0 {
        return None;
    }
    let mut seen = seen.to_vec();
    seen.sort_unstable();
    seen.dedup();
    let first = first_dts - step / 4;
    let mut out = Vec::new();
    for w in seen.windows(2).filter(|w| w[1] > first) {
        let gap = w[1] - w[0];
        let n = (2 * gap + step) / (2 * step);
        if (gap - n * step).abs() * 4 > step {
            return None;
        }
        // Places d'avant `first` : sautées, leur nombre n'est pas borné.
        let from = ((first - w[0]) / step - 1).max(1);
        for k in from..n {
            let at = w[0] + i64::try_from(i128::from(gap) * i128::from(k) / i128::from(n)).ok()?;
            if at < first {
                continue;
            }
            if out.len() == most {
                return None;
            }
            out.push(at);
        }
    }
    Some(out)
}

/// PTS des `n` images manquantes, croissants ; `None` : la grille ne les donne pas. `seen` : PTS lus
/// autour de la perte ; `first_dts` : DTS de la 1re manquante, sous lequel aucune n'est présentée.
pub(crate) fn places(seen: &[i64], first_dts: i64, step: i64, n: u32) -> Option<Vec<i64>> {
    let n = usize::try_from(n).ok()?;
    holes(seen, first_dts, step, n).filter(|p| p.len() == n)
}

/// Parité du 1er champ des images codées en deux champs, d'après des AU qui se suivent ; `None` : rien ne le
/// dit.
///
/// - Un IDR ouvre toujours une image : le 2e champ n'en est jamais un.
/// - H.264 : deux champs de référence de même `frame_num` et de parités opposées font une image.
/// - MPEG-2 : une image ne mêle pas les types, sauf un 1er champ I suivi d'un P (H.262 §6.1.1.4.1) ; tout
///   autre changement de type ouvre donc une image.
fn first_parity(aus: &[&ResolvedAu]) -> Option<Field> {
    let idr = |au: &&&ResolvedAu| is_field(au) && au.meta.rap == RapClass::Idr;
    if let Some(au) = aus.iter().find(idr) {
        return Some(au.meta.field);
    }
    aus.windows(2).find_map(|w| {
        let (a, b) = (w[0], w[1]);
        if !is_field(a) || !is_field(b) || a.hole.is_some() || a.unreadable {
            return None;
        }
        let (kind, next) = (a.meta.picture, b.meta.picture);
        if a.meta.frame_num.is_some() {
            let pair = a.meta.reference
                && a.meta.frame_num == b.meta.frame_num
                && a.meta.field != b.meta.field;
            return pair.then_some(a.meta.field);
        }
        let opens = kind != next && (kind, next) != (PictureType::I, PictureType::P);
        opens.then_some(b.meta.field)
    })
}

/// Fin d'une image coupée par le début de la vidéo.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CutHead {
    pub(crate) why: LostWhy,
    pub(crate) head: Head,
    /// Des paquets embrouillés avant le premier PES : d'autres images peuvent être illisibles.
    pub(crate) unreadable: bool,
    /// Une perte sur le PID de la vidéo, avant le premier PES.
    pub(crate) loss: Option<HeadLoss>,
}

/// Perte entre la tête et le premier PES : rien ne dit combien d'images y sont.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HeadLoss {
    /// 1er paquet reçu après elle : offset et numéro.
    pub(crate) offset: u64,
    pub(crate) packet: u64,
    /// Paquets perdus, au moins ; `None` : inconnu.
    pub(crate) packets: Option<u8>,
    /// Octets reçus après elle, avant ce PES.
    pub(crate) tail: Option<Head>,
}

/// La même, décidée.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HeadPicture {
    pub(crate) cut: CutHead,
    /// PTS de l'AU suivante (33 bits), et de combien le DTS déduit de la tête le précède.
    pub(crate) next: Option<(u64, i64)>,
    /// 1, ou 2 si la vidéo est codée en champs.
    pub(crate) fields: u8,
    /// L'AU suivante est un 2e champ. Sans perte entre elles, la tête en est le 1er : pas d'entrée à elle.
    pub(crate) mate: bool,
    /// Une limite reconstituée entre la tête et l'AU suivante.
    pub(crate) soft: bool,
}

/// Dernière perte dans une AU, ou à sa fin : où l'AU s'arrête si ce qui suit est à une autre image.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Hole {
    /// À une limite reconstituée ; donné par la porte.
    pub(crate) soft: bool,
    /// Offset d'ES.
    pub(crate) at: u64,
    /// 1er paquet reçu sur le PID après elle, et son offset.
    pub(crate) packet: u64,
    pub(crate) offset: u64,
    /// Fin de l'AU arrêtée à la perte, et paquet de son dernier octet.
    pub(crate) end: EsPos,
    pub(crate) last_packet: u64,
    /// 1er octet reçu après la perte et son paquet ; `None` : rien jusqu'à la fin de l'AU.
    pub(crate) tail: Option<(EsPos, u64)>,
    /// Le début de tranche de l'AU a été lu avant la perte.
    pub(crate) start_read: bool,
}

/// Image perdue à ajouter à l'index.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LostPicture {
    pub(crate) why: LostWhy,
    pub(crate) count: LostCount,
    pub(crate) packets: Option<u8>,
    /// PTS et DTS déduits (33 bits) ; `None` : inconnus.
    pub(crate) pts: Option<u64>,
    pub(crate) dts: Option<u64>,
    /// 1, ou 2 si l'image est codée en deux champs.
    pub(crate) fields: u8,
    pub(crate) es_start: u64,
    pub(crate) es_end: u64,
    pub(crate) start: EsPos,
    pub(crate) end: EsPos,
    pub(crate) packet_index: u64,
    pub(crate) last_packet: u64,
    /// Offset du 1er paquet reçu après la perte.
    pub(crate) offset: u64,
    /// 1re entrée de la perte : nombre d'entrées `One` qu'elle a.
    pub(crate) first_of: Option<u32>,
    /// La perte est à une limite reconstituée.
    pub(crate) soft: bool,
}

/// Ce qui passe la porte, dans l'ordre.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Item {
    Au(ResolvedAu),
    Lost(LostPicture),
    /// Fin d'une image dont le début précède la vidéo ; avant toute AU.
    Head(HeadPicture),
    /// AU écartée, commencée à cet offset s'il est connu.
    Skip(Option<u64>),
    /// Paquet d'un `discontinuity_indicator` du PCR.
    Discontinuity(u64),
    /// Discontinuité déclarée hors bande, à cet offset ; vrai : un segment entier manque devant lui.
    Declared(u64, bool),
    /// Limite reconstituée.
    Soft(u64),
}

/// Image datée : PTS, DTS (celui du PTS à défaut) et paquet de début.
#[derive(Debug, Clone, Copy)]
struct Dated {
    pts: u64,
    dts: u64,
    start: u64,
}

/// `au` est lue, et c'est un champ.
fn is_field(au: &ResolvedAu) -> bool {
    au.start_lost.is_none() && au.meta.field != Field::Frame
}

fn dated(au: &ResolvedAu) -> Option<Dated> {
    let pts = au.pts?;
    Some(Dated {
        pts,
        dts: au.dts.unwrap_or(pts),
        start: au.start.packet_offset,
    })
}

/// Ce que les AU sorties de la porte disent de la cadence.
#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // faits indépendants, un par champ
struct Cadence {
    last: Option<Dated>,
    /// Champs reçus depuis `last`, elle comprise ; une trame en vaut deux.
    units: u32,
    /// Un champ au moins parmi elles.
    by_field: bool,
    /// Une perte ou de l'embrouillage depuis `last` : l'écart suivant n'est pas celui d'une image.
    lossy: bool,
    /// De l'embrouillage depuis `last`.
    unreadable: bool,
    /// Derniers écarts de DTS par image, positifs ; oubliés à une rupture d'horloge.
    steps: VecDeque<i64>,
    /// Derniers PTS, ceux des 2es champs exceptés ; oubliés à une rupture d'horloge.
    recent: VecDeque<u64>,
    /// PTS à lire avant que les images sans PTS sortent de `recent` : leurs places y paraissent vides.
    blurred: usize,
    /// Un DTS a été lu ; une image B a été lue. Des B sans aucun DTS : `DTS = PTS` n'y est pas un instant
    /// de décodage.
    explicit: bool,
    b_frames: bool,
    /// Parité du 1er champ des images, et 1er champ qui attend son 2e.
    first: Option<Field>,
    open: Option<Field>,
    /// `open` est supposé : la parité de la dernière AU n'est pas lue.
    guessed: bool,
    /// La dernière AU est un champ.
    fields: bool,
}

impl Cadence {
    fn remember(&mut self, pts: u64) {
        if self.recent.len() == RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back(pts);
        self.blurred = self.blurred.saturating_sub(1);
    }

    /// Une image sans PTS est passée.
    fn blur(&mut self) {
        self.blurred = RECENT;
    }

    /// `au` est le 2e champ d'une image.
    fn is_second(&self, au: &ResolvedAu) -> bool {
        au.start_lost.is_none()
            && au.meta.field != Field::Frame
            && self.first.is_some_and(|f| f != au.meta.field)
    }

    /// La dernière AU est un 1er champ, lu, qui attend son 2e.
    fn waits(&self) -> bool {
        self.open.is_some() && !self.guessed
    }

    /// `au`, qui suit la dernière sortie, est le 2e champ d'une image, même sans que sa parité soit lue.
    fn follows_as_second(&self, au: &ResolvedAu) -> bool {
        self.is_second(au) || (au.start_lost.is_some() && self.waits())
    }

    fn see_field(&mut self, au: &ResolvedAu) {
        let field = au.meta.field;
        self.guessed = au.start_lost.is_some();
        if au.start_lost.is_some() {
            // Parité non lue : l'autre champ de l'image, ou le 1er de la suivante.
            self.open = match self.open {
                None if self.fields => self.first,
                _ => None,
            };
            return;
        }
        self.fields = field != Field::Frame;
        self.open = match (self.open, self.first) {
            _ if !self.fields || au.alone => None,
            (Some(open), _) if open != field => {
                self.first = Some(open);
                None
            }
            (None, Some(first)) if first != field => None,
            _ => Some(field),
        };
    }

    /// Champs que vaut une AU dont la structure est `field`.
    fn units_of(field: bool) -> u32 {
        if field { 1 } else { 2 }
    }

    /// `au` sort de la porte ; `broken` : une rupture d'horloge la sépare de `last`.
    fn see(&mut self, au: &ResolvedAu, broken: bool) {
        let unread_second = self.follows_as_second(au);
        self.see_field(au);
        // Après `see_field` : la 1re paire vient peut-être de dire la parité.
        let second = unread_second || self.is_second(au);
        let units = Cadence::units_of(self.fields);
        self.explicit |= au.dts.is_some();
        self.b_frames |= au.meta.picture == PictureType::B;
        let Some(d) = dated(au) else {
            self.units = self.units.saturating_add(units);
            self.by_field |= self.fields;
            self.lossy |= au.hole.is_some() || au.unreadable;
            self.unreadable |= au.unreadable;
            self.blur();
            return;
        };
        if broken {
            self.steps.clear();
            self.recent.clear();
        } else if let Some(last) = self.last.filter(|_| !self.lossy) {
            let step = 2 * wrap_diff(d.dts, last.dts) / i64::from(self.units.max(1));
            if step > 0 {
                if self.steps.len() == STEPS {
                    self.steps.pop_front();
                }
                self.steps.push_back(step);
            }
        }
        if !second {
            self.remember(d.pts);
        }
        (self.last, self.units, self.by_field) = (Some(d), units, self.fields);
        self.lossy = au.hole.is_some() || au.unreadable;
        self.unreadable = au.unreadable;
    }
}

#[derive(Debug, Clone, Copy)]
struct Held {
    item: Item,
    /// L'écart de DTS où elle se trouve est déjà jugé.
    judged: bool,
}

impl Held {
    fn au(&self) -> Option<&ResolvedAu> {
        match &self.item {
            Item::Au(au) => Some(au),
            _ => None,
        }
    }
}

/// Ce que l'attente peut encore donner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rest {
    /// D'autres AU viennent.
    More,
    /// La porte est pleine : juger avec ce qu'elle a.
    Full,
    /// Fin du flux.
    End,
}

/// Jugement de l'écart qui commence à la 1re AU retenue.
enum Verdict {
    Wait,
    /// Rien à ajouter ; `until` : rang de l'image datée qui ferme l'écart.
    Nothing {
        until: usize,
        mates: Mates,
        /// Une perte y est quand même.
        lossy: bool,
    },
    Lost {
        until: usize,
        mates: Mates,
        entries: Vec<LostPicture>,
        /// Les octets reçus après la perte vont à la dernière image perdue.
        cut: bool,
        /// Perte du flux entier, sans trou au compteur : 1er paquet reçu après elle.
        damaged: Option<u64>,
    },
}

/// Champs perdus d'images dont l'autre champ est reçu : le 2e de l'AU d'avant la perte, le 1er de celle
/// d'après.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Mates {
    before: bool,
    after: bool,
}

impl Mates {
    fn count(self) -> u32 {
        u32::from(self.before) + u32::from(self.after)
    }
}

/// L'écart de DTS qui contient la perte.
struct Span {
    /// Images datées d'avant et d'après.
    from: Dated,
    to: Dated,
    /// Parts comptées par image : 2 si un champ est en jeu, sinon 1.
    per: u32,
    /// Parts reçues de `from`, comprise, à l'AU de la perte, comprise, et jusqu'à `to`, exclue.
    upto: u32,
    known: u32,
    interval: i64,
    broken: bool,
    /// Pertes dans d'autres AU de l'écart.
    several: bool,
    /// L'écart prouve quelque chose : DTS dignes de foi, et rien d'embrouillé entre les deux.
    proof: bool,
}

impl Span {
    /// Parts d'image qui manquent, `extra` champs perdus comptés à part.
    fn missing(&self, steps: &[i64], extra: u32) -> Missing {
        if !self.broken && !self.proof {
            return Missing::None;
        }
        let known = self.known.saturating_add(extra).saturating_sub(1);
        missing_per(
            i64::from(self.per),
            steps,
            self.interval,
            known,
            self.broken,
        )
    }
}

/// La porte : retient les AU qui suivent une perte jusqu'à savoir combien d'images manquent, et où.
#[derive(Debug, Default)]
pub(crate) struct Gate {
    queue: VecDeque<Held>,
    /// AU et AU écartées de `queue`, `MAX_HELD` au plus.
    held: usize,
    /// Offsets des ruptures d'horloge et des pertes du flux entier (offset et numéro du 1er paquet reçu
    /// après elles), pas encore dépassés.
    /// `true` : la rupture suit un segment absent.
    breaks: VecDeque<(u64, bool)>,
    losses: VecDeque<(u64, u64)>,
    /// Offsets des limites reconstituées pas encore dépassées.
    soft: VecDeque<u64>,
    cadence: Cadence,
    /// Entrées ajoutées.
    added: u32,
    /// Tête pas encore placée : tout ce qui la suit attend.
    head: Option<CutHead>,
    /// Voir `LossTracker::damaged_from`, au dernier paquet lu.
    pub(crate) damaged_from: Option<u64>,
    /// La PMT de la vidéo est arrivée aussitôt après le début du fichier ; `None` : attendre qu'un PCR le dise.
    near_pmt: Option<bool>,
}

impl Gate {
    /// `added` : entrées déjà ajoutées à cette vidéo.
    pub(crate) fn new(added: u32) -> Gate {
        Gate {
            added,
            near_pmt: Some(false),
            ..Gate::default()
        }
    }

    pub(crate) fn added(&self) -> u32 {
        self.added
    }

    /// Rien n'est retenu.
    pub(crate) fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// AU suivante du flux ; sans perte, elle va droit dans `out`.
    pub(crate) fn push(&mut self, au: ResolvedAu, out: &mut Vec<Item>) {
        let quiet = self.losses.is_empty() && self.head.is_none();
        if self.queue.is_empty() && quiet && au.hole.is_none() {
            self.emit(Item::Au(au), out);
            return;
        }
        self.hold(Item::Au(au));
        self.held += 1;
        self.settle(Rest::More, out);
    }

    /// Autre chose qu'une AU, à sa place dans le flux.
    pub(crate) fn pass(&mut self, item: Item, out: &mut Vec<Item>) {
        if self.queue.is_empty() && self.head.is_none() {
            out.push(item);
            return;
        }
        if let Item::Skip(_) = item {
            self.hold(item);
            self.held += 1;
            self.settle(Rest::More, out);
            return;
        }
        // Un signal qui en répète un autre depuis la dernière AU n'apprend rien ; pour une limite
        // reconstituée, la dernière compte. Un segment absent, lui, s'ajoute à une simple déclaration, à son offset.
        let kind = std::mem::discriminant(&item);
        let since = self
            .queue
            .iter_mut()
            .rev()
            .take_while(|h| !matches!(h.item, Item::Au(_) | Item::Skip(_)));
        for h in since {
            if let (Item::Declared(_, false), Item::Declared(_, true)) = (&h.item, &item) {
                break;
            }
            if std::mem::discriminant(&h.item) == kind {
                if let Item::Soft(_) = item {
                    h.item = item;
                }
                return;
            }
        }
        self.hold(item);
    }

    /// Un PCR à venir dira quand la PMT est arrivée ([`Gate::pmt_dated`]).
    pub(crate) fn date_pmt(&mut self) {
        self.near_pmt = None;
    }

    /// Elle est arrivée aussitôt après le début du fichier (`near`), ou rien ne le dit.
    pub(crate) fn pmt_dated(&mut self, near: bool) {
        self.near_pmt = Some(near);
    }

    /// La vidéo commence par la fin d'une image ; aucune AU n'est encore venue.
    pub(crate) fn cut_head(&mut self, cut: CutHead) {
        self.head = Some(cut);
    }

    fn hold(&mut self, item: Item) {
        self.queue.push_back(Held {
            item,
            judged: false,
        });
    }

    /// Rupture d'horloge au paquet d'offset `at` ; `absent` : un segment entier manque devant lui.
    pub(crate) fn clock_break(&mut self, at: u64, absent: bool) {
        if self.breaks.len() == MAX_MARKS {
            self.breaks.pop_back();
        }
        self.breaks.push_back((at, absent));
    }

    /// Le flux entier a perdu des octets devant le paquet `packet`, d'offset `at`.
    pub(crate) fn stream_loss(&mut self, at: u64, packet: u64) {
        if self.losses.len() == MAX_MARKS {
            self.losses.pop_back();
        }
        self.losses.push_back((at, packet));
    }

    /// Limite reconstituée devant le paquet d'offset `at`.
    pub(crate) fn soft_boundary(&mut self, at: u64) {
        if self.soft.len() == MAX_MARKS {
            self.soft.pop_back();
        }
        self.soft.push_back(at);
    }

    /// Juge tout de suite ce qui est retenu ; `end` : le flux est fini.
    pub(crate) fn flush(&mut self, end: bool, out: &mut Vec<Item>) {
        self.settle(if end { Rest::End } else { Rest::Full }, out);
    }

    /// Rend ce qui n'attend plus rien. `Full` et `End` vident la porte.
    fn settle(&mut self, rest: Rest, out: &mut Vec<Item>) {
        if let Some(cut) = self.head {
            let Some(head) = self.place(cut, rest) else {
                return;
            };
            self.head = None;
            let second = self.queue.iter_mut().find_map(|h| match &mut h.item {
                Item::Au(au) => Some(au),
                _ => None,
            });
            if let Some(second) = second.filter(|_| head.mate) {
                if head.cut.loss.is_some() {
                    second.lose_first_field();
                } else {
                    second.first_cut = Some(head.cut.why);
                    second.keep_alone();
                }
                second.meta.rap = RapClass::None;
            }
            out.push(Item::Head(head));
        }
        while let Some(front) = self.queue.front() {
            if front.judged || front.au().is_none() {
                self.next(out);
                continue;
            }
            let rest = if rest == Rest::More && self.held >= MAX_HELD {
                Rest::Full
            } else {
                rest
            };
            match self.judge(rest) {
                Verdict::Wait => return,
                Verdict::Nothing {
                    until,
                    mates,
                    lossy,
                } => {
                    self.close(until, mates);
                    self.next(out);
                    self.cadence.lossy |= lossy;
                }
                Verdict::Lost {
                    until,
                    mates,
                    entries,
                    cut,
                    damaged,
                } => {
                    self.close(until, mates);
                    if let Some(Held {
                        item: Item::Au(a), ..
                    }) = self.queue.front_mut()
                    {
                        if cut {
                            a.cut();
                        }
                        a.loss = a.loss.or(damaged);
                    }
                    self.next(out);
                    self.cadence.lossy = true;
                    self.added = self
                        .added
                        .saturating_add(u32::try_from(entries.len()).unwrap_or(u32::MAX));
                    for e in entries {
                        match e.pts {
                            Some(pts) => self.cadence.remember(pts),
                            None => self.cadence.blur(),
                        }
                        out.push(Item::Lost(e));
                    }
                }
            }
        }
    }

    /// L'écart qui va de la 1re AU à celle de rang `until` est jugé.
    fn close(&mut self, until: usize, mates: Mates) {
        for h in self.queue.iter_mut().take(until) {
            h.judged = true;
        }
        let mut aus = self.queue.iter_mut().filter_map(|h| match &mut h.item {
            Item::Au(au) => Some(au),
            _ => None,
        });
        let (before, after) = (aus.next(), aus.next());
        if let Some(a) = before.filter(|_| mates.before) {
            a.alone = true;
        }
        if let Some(c) = after.filter(|_| mates.after) {
            c.lose_first_field();
        }
    }

    /// Rend la 1re chose retenue.
    fn next(&mut self, out: &mut Vec<Item>) {
        if let Some(h) = self.queue.pop_front() {
            self.held -= usize::from(matches!(h.item, Item::Au(_) | Item::Skip(_)));
            self.emit(h.item, out);
        }
    }

    fn emit(&mut self, mut item: Item, out: &mut Vec<Item>) {
        match &mut item {
            Item::Au(au) => {
                let start = au.start.packet_offset;
                if let Some(h) = au.hole.as_mut().filter(|_| au.start_lost.is_some()) {
                    h.soft = self.soft.iter().any(|&s| s > start && s <= h.offset);
                }
                let broken = self.breaks.front().is_some_and(|b| b.0 <= start);
                self.cadence.see(au, broken);
                if au.pts.is_some() {
                    while self.breaks.front().is_some_and(|b| b.0 <= start) {
                        self.breaks.pop_front();
                    }
                }
                while self.losses.front().is_some_and(|l| l.0 <= start) {
                    self.losses.pop_front();
                }
                while self.soft.front().is_some_and(|&s| s <= start) {
                    self.soft.pop_front();
                }
            }
            Item::Skip(_) => {
                let c = &mut self.cadence;
                c.units = c.units.saturating_add(Cadence::units_of(c.fields));
                c.by_field |= c.fields;
                c.blur();
            }
            _ => {}
        }
        out.push(item);
    }
}

impl Gate {
    /// AU retenues et leur rang, à partir du rang `from`.
    fn aus(&self, from: usize) -> impl Iterator<Item = (usize, &ResolvedAu)> {
        self.queue
            .iter()
            .enumerate()
            .skip(from)
            .filter_map(|(i, h)| Some((i, h.au()?)))
    }

    /// Une rupture d'horloge entre les paquets `from` (exclu) et `to`.
    fn broken(&self, from: u64, to: u64) -> bool {
        self.breaks.iter().any(|b| b.0 > from && b.0 <= to)
    }

    /// Un segment absent entre les paquets `from` (exclu) et `to`.
    fn absent(&self, from: u64, to: u64) -> bool {
        self.breaks.iter().any(|b| b.1 && b.0 > from && b.0 <= to)
    }

    /// Perte du flux entier dans l'AU `au` ou entre elle et `next`.
    fn stream_loss_after(&self, au: &ResolvedAu, next: &ResolvedAu) -> Option<(u64, u64)> {
        let (from, to) = (au.start.packet_offset, next.start.packet_offset);
        self.losses
            .iter()
            .find(|l| l.0 > from && l.0 <= to)
            .copied()
    }

    /// Ce que les AU d'après disent de la tête `cut` : son DTS, d'après leur cadence, et, dans une vidéo codée
    /// en champs, si la 1re finit la même image. `None` : attendre d'autres AU.
    fn place(&self, mut cut: CutHead, rest: Rest) -> Option<HeadPicture> {
        // Le début n'est avant le fichier que si rien ne manque devant la tête.
        let damaged = self.damaged_from.is_some_and(|d| d < cut.head.packet);
        if cut.why == LostWhy::CaptureStart && damaged {
            cut.why = LostWhy::PesStart;
        }
        let more = rest == Rest::More && self.held < MAX_HELD;
        if cut.why == LostWhy::BeforePmt && !damaged {
            match self.near_pmt {
                None if more => return None,
                Some(true) => cut.why = LostWhy::NearPmt,
                _ => {}
            }
        }
        let aus: Vec<&ResolvedAu> = self.aus(0).map(|x| x.1).collect();
        let Some(&first) = aus.first() else {
            return (!more).then_some(HeadPicture {
                cut,
                next: None,
                fields: 1,
                mate: false,
                soft: false,
            });
        };
        let (from, to) = (cut.head.offset, first.start.packet_offset);
        let between = |at: u64| at > from && at <= to;
        // Le flux a perdu des octets, mais le compteur de la vidéo est continu : rien ne dit qu'une image
        // manque.
        let doubt = self.losses.iter().any(|l| between(l.0));
        let parity = first_parity(&aus);
        if is_field(first) && parity.is_none() && more {
            return None;
        }
        let second = |au: &ResolvedAu| is_field(au) && parity.is_some_and(|p| p != au.meta.field);
        let mut out = HeadPicture {
            cut,
            next: None,
            fields: 1 + u8::from(is_field(first)),
            mate: second(first),
            soft: self.soft.iter().any(|&s| between(s)),
        };
        if cut.loss.is_some() || cut.unreadable || doubt || out.mate {
            return Some(out);
        }
        // DTS des images qui se suivent sans rien qui les sépare, tête comprise.
        let (mut stamps, mut before) = (Vec::new(), cut.head.offset);
        for au in &aus {
            let start = au.start.packet_offset;
            let lost = self.losses.iter().any(|l| l.0 > before && l.0 <= start);
            if stamps.len() > FIXED || lost || self.broken(before, start) {
                break;
            }
            before = start;
            if !second(au) {
                let Some(d) = dated(au) else {
                    return Some(out);
                };
                stamps.push(d);
            }
            if au.hole.is_some() || au.unreadable || (is_field(au) && parity.is_none()) {
                return Some(out);
            }
        }
        if stamps.len() <= FIXED && more {
            return None;
        }
        let steps: Vec<i64> = stamps
            .windows(2)
            .map(|w| wrap_diff(w[1].dts, w[0].dts))
            .collect();
        if let (Some((step, true)), [from, ..]) = (median(&steps), &stamps[..])
            && steps.len() >= FIXED
            && self.trusted()
        {
            out.next = Some((from.pts, wrap_diff(from.pts, from.dts) + step));
        }
        Some(out)
    }

    fn judge(&self, rest: Rest) -> Verdict {
        let wait = |until| {
            if rest == Rest::More {
                Verdict::Wait
            } else {
                Verdict::Nothing {
                    until,
                    mates: Mates::default(),
                    lossy: true,
                }
            }
        };
        let nothing = |until, mates, lossy| Verdict::Nothing {
            until,
            mates,
            lossy,
        };
        let Some(a) = self.queue.front().and_then(Held::au) else {
            return nothing(1, Mates::default(), false);
        };
        let start = a.start.packet_offset;
        if a.hole.is_none() && !self.losses.iter().any(|l| l.0 > start) {
            return nothing(1, Mates::default(), false);
        }
        let Some((_, next)) = self.aus(1).next() else {
            return wait(1);
        };
        let stream = self.stream_loss_after(a, next);
        if a.hole.is_none() && stream.is_none() {
            return nothing(1, Mates::default(), false);
        }
        // Image datée d'avant : `a`, ou la dernière sortie.
        let c = &self.cadence;
        let Some(from) = dated(a).or(c.last) else {
            return nothing(1, Mates::default(), true);
        };
        let Some((until, to)) = self.aus(1).find_map(|(i, au)| Some((i, dated(au)?))) else {
            return wait(1);
        };
        let units = self.units(until);
        let span = self.span((a, next), from, (until, to), &units);
        let by_field = span.per == 2;
        if by_field && c.first.is_none() && !span.broken {
            // Parité inconnue : un champ perdu ne se distingue pas d'une image perdue.
            return nothing(until, Mates::default(), true);
        }
        let Some(steps) = self.steps(&span, until, rest) else {
            return Verdict::Wait;
        };
        let mates = self.mates((a, next), units[0] == 1, &span, &steps);
        if self.absent(from.start, to.start) {
            return nothing(until, mates, true);
        }
        let mut count = span.missing(&steps, mates.count());
        if by_field {
            count = count.of_fields();
        }
        if span.several && matches!(count, Missing::Exactly(_)) {
            count = Missing::Unknown(CountDoubt::SeveralLosses);
        }
        let full = self.added >= MAX_LOST_PICTURES;
        let (counts, stamps) = match count {
            Missing::None => return nothing(until, mates, true),
            Missing::Exactly(n) if n > 1 && (full || n > MAX_LOST_PICTURES - self.added) => {
                (vec![LostCount::About(n)], vec![(None, None)])
            }
            Missing::Exactly(n) => {
                let Some(stamps) = self.stamps((a, next), &span, mates, &steps, n, rest) else {
                    return Verdict::Wait;
                };
                (vec![LostCount::One; stamps.len()], stamps)
            }
            Missing::About(n) => (vec![LostCount::About(n)], vec![(None, None)]),
            Missing::Unknown(doubt) => (vec![LostCount::Unknown(doubt)], vec![(None, None)]),
        };
        // Une seule perte, et une image au moins dont le début y est : ce qui la suit est à la dernière.
        let sure = !span.several && !span.broken && !mates.after;
        let hole = a.hole.filter(|h| sure && h.tail.is_some());
        // Codée comme l'image d'avant.
        let fields = if units[0] == 1 { 2 } else { 1 };
        let mut entries = entries(a, next, hole, stream, &counts, &stamps, fields);
        if let Some(first) = entries.first_mut() {
            let seen = a.hole.map(|h| h.offset).or(stream.map(|l| l.0));
            let seen = seen.unwrap_or(first.offset);
            first.soft = self.soft.iter().any(|&s| s > start && s <= seen);
        }
        Verdict::Lost {
            until,
            mates,
            entries,
            cut: hole.is_some(),
            damaged: stream.map(|l| l.1).filter(|_| !span.broken),
        }
    }

    /// L'écart de DTS qui va de `from` à `to`, image datée de rang `until` ; `units` : champs que valent
    /// les AU retenues avant elle.
    fn span(
        &self,
        (a, next): (&ResolvedAu, &ResolvedAu),
        from: Dated,
        (until, to): (usize, Dated),
        units: &[u32],
    ) -> Span {
        let c = &self.cadence;
        // `from` est déjà sortie : ce qui l'a suivie compte aussi.
        let out = dated(a).is_none();
        let before = if out { c.units } else { 0 };
        let upto = before.saturating_add(units[0]);
        let received = units[1..].iter().fold(upto, |n, u| n.saturating_add(*u));
        let held = || self.aus(0).take_while(|x| x.0 < until).map(|x| x.1);
        let last = self.queue.get(until).and_then(Held::au);
        let by_field = units.contains(&1) || (out && c.by_field) || last.is_some_and(is_field);
        let parts = |n: u32| if by_field { n } else { n / 2 };
        let unreadable = (out && c.unreadable) || held().any(|au| au.unreadable);
        Span {
            from,
            to,
            per: if by_field { 2 } else { 1 },
            upto: parts(upto),
            known: parts(received),
            interval: wrap_diff(to.dts, from.dts),
            broken: self.broken(from.start, to.start),
            several: held().skip(1).any(|au| au.hole.is_some())
                || self
                    .losses
                    .iter()
                    .any(|l| l.0 > next.start.packet_offset && l.0 <= to.start),
            proof: self.trusted() && !unreadable,
        }
    }

    /// Champs que vaut chaque AU retenue avant le rang `until` ; une trame en vaut deux. Une AU dont la
    /// structure n'est pas lue est un champ si l'AU d'avant attend son 2e, ou si ses deux voisines en sont ;
    /// sinon une trame.
    fn units(&self, until: usize) -> Vec<u32> {
        let c = &self.cadence;
        let mut last = c.fields;
        let mut waited = c.waits();
        let mut out = Vec::new();
        for (i, h) in self.queue.iter().enumerate().take(until) {
            let read = match &h.item {
                Item::Au(au) if au.start_lost.is_none() => Some(is_field(au)),
                Item::Au(_) | Item::Skip(_) => None,
                _ => continue,
            };
            last = read.unwrap_or_else(|| {
                let next = self.aus(i + 1).find(|x| x.1.start_lost.is_none());
                waited || (last && next.is_none_or(|x| is_field(x.1)))
            });
            waited = false;
            out.push(Cadence::units_of(last));
        }
        out
    }

    /// Écarts de DTS par image dont se déduit le compte : ceux d'avant la perte, à défaut ceux des AU
    /// retenues après elle. Vide : rien à en tirer. `None` : attendre d'autres AU.
    fn steps(&self, span: &Span, until: usize, rest: Rest) -> Option<Vec<i64>> {
        if span.broken || span.interval < 0 || !span.proof {
            return Some(Vec::new());
        }
        if !self.cadence.steps.is_empty() {
            return Some(self.cadence.steps.iter().copied().collect());
        }
        let mut after = Vec::new();
        let spoiled = |au: &ResolvedAu| au.hole.is_some() || au.unreadable;
        let units = |au| Cadence::units_of(is_field(au));
        let Some(first) = self.queue[until].au() else {
            return Some(after);
        };
        let (mut last, mut since, mut lossy) = (span.to, units(first), spoiled(first));
        for (_, au) in self.aus(until + 1) {
            if let Some(d) = dated(au) {
                let step = 2 * wrap_diff(d.dts, last.dts) / i64::from(since);
                if self.broken(last.start, d.start) {
                    break;
                }
                if step > 0 && !lossy {
                    after.push(step);
                }
                (last, since, lossy) = (d, units(au), false);
            } else {
                since += units(au);
            }
            lossy |= spoiled(au);
            if after.len() == STEPS {
                break;
            }
        }
        if after.len() < FIXED && rest == Rest::More {
            return None;
        }
        Some(after)
    }

    /// `DTS = PTS` est digne de foi quand le PES n'a pas de DTS (`DtsTrust` de l'index).
    fn trusted(&self) -> bool {
        let c = &self.cadence;
        c.explicit
            || self.aus(0).any(|(_, au)| au.dts.is_some())
            || !(c.b_frames || self.aus(0).any(|(_, au)| au.meta.picture == PictureType::B))
    }

    /// Champs perdus dont l'autre est reçu, d'après les parités de part et d'autre de la perte.
    /// `of_field` : `a` est comptée pour un champ.
    fn mates(
        &self,
        (a, next): (&ResolvedAu, &ResolvedAu),
        of_field: bool,
        span: &Span,
        steps: &[i64],
    ) -> Mates {
        let c = &self.cadence;
        let field = is_field;
        let read = |au: &ResolvedAu| au.start_lost.is_none();
        let Some(first) = c.first else {
            return Mates::default();
        };
        if !of_field && !field(next) {
            return Mates::default();
        }
        // `a` attend son 2e champ ; `next` est un 2e champ (`None` : parité non lue).
        let before = of_field
            && if read(a) {
                a.meta.field == first
            } else {
                c.open.is_none()
            };
        let after = read(next).then(|| field(next) && next.meta.field != first);
        // `next` peut être le 2e champ de `a`, même comptée pour une trame faute d'être lue : l'écart le dit.
        let waits = before || (!read(a) && !of_field);
        let pair = waits && after != Some(false) && span.missing(steps, 0) == Missing::None;
        if pair || (before && after == Some(true) && span.broken) {
            return Mates::default();
        }
        let after = after.unwrap_or_else(
            || matches!(span.missing(steps, u32::from(before)), Missing::Exactly(n) if n % 2 == 1),
        );
        Mates { before, after }
    }

    /// (PTS, DTS) des `n` images perdues, une fois sûr qu'aucune AU à venir n'a un PTS parmi les leurs ;
    /// `None` : attendre. PTS inconnus si la grille ne les donne pas.
    fn stamps(
        &self,
        (a, next): (&ResolvedAu, &ResolvedAu),
        span: &Span,
        mates: Mates,
        steps: &[i64],
        n: u32,
        rest: Rest,
    ) -> Option<Vec<(Option<u64>, Option<u64>)>> {
        let per = i64::from(span.per);
        // Tout est relatif au DTS de l'image datée d'avant.
        let base = span.from.dts;
        let total = i64::from(span.known + mates.count()) + i64::from(n) * per;
        let first = i64::from(span.upto) + i64::from(mates.before);
        let dts = |k: i64| span.interval * (first + k * per) / total;
        let step = (2 * span.interval * per + total) / (2 * total);
        let last = dts(i64::from(n) - 1);
        let mut seen: Vec<i64> = self
            .cadence
            .recent
            .iter()
            .map(|&p| wrap_diff(p, base))
            .collect();
        let mut newest = i64::MIN;
        // Des images sans PTS laissent des places vides qui ne sont pas à celles-ci.
        let mut blurred = self.cadence.blurred > 0;
        let mut closed = rest == Rest::End;
        let mut before = span.from.start;
        for au in std::iter::once(a).chain(self.aus(1).map(|x| x.1)) {
            let Some(d) = dated(au) else {
                blurred = true;
                continue;
            };
            if self.broken(before, d.start) {
                // Plus rien n'est daté sur l'ancienne horloge.
                closed = true;
                break;
            }
            before = d.start;
            newest = newest.max(wrap_diff(d.dts, base));
            let second = if d.start == a.start.packet_offset {
                self.cadence.follows_as_second(au)
            } else {
                self.cadence.is_second(au)
            };
            if !second {
                seen.push(wrap_diff(d.pts, base));
            } else if mates.after && d.start == next.start.packet_offset {
                // Son 1er champ est perdu : la place de l'image est une demi-durée plus tôt.
                seen.push(wrap_diff(d.pts, base) - step / 2);
            }
        }
        let early = !closed && newest <= last + REORDER * step;
        if early && rest == Rest::More {
            return None;
        }
        if !closed {
            seen.retain(|&p| p <= newest);
        }
        let even = median(steps).is_some_and(|m| m.1);
        let at = if !even || early || (closed && blurred) {
            None
        } else if closed {
            trailing(&seen, dts(0), step, n)
        } else {
            places(&seen, dts(0), step, n)
        };
        let raw = |rel: i64| {
            u64::try_from(i64::try_from(base).unwrap_or(0).wrapping_add(rel) & MASK_33).ok()
        };
        Some(
            (0..i64::from(n))
                .zip(0usize..)
                .map(|(k, i)| (at.as_ref().and_then(|p| raw(*p.get(i)?)), raw(dts(k))))
                .collect(),
        )
    }
}

/// Comme [`places`], quand plus aucune image ne vient : les manquantes que rien ne suit en présentation
/// sont après la dernière.
fn trailing(seen: &[i64], first_dts: i64, step: i64, n: u32) -> Option<Vec<i64>> {
    let n = usize::try_from(n).ok()?;
    let mut out = holes(seen, first_dts, step, n)?;
    let mut at = *seen.iter().max()?;
    while out.len() < n {
        at += step;
        out.push(at);
    }
    Some(out)
}

/// Entrées d'une perte entre `a` et `next`. `hole` : perte dont la suite revient à la dernière image.
fn entries(
    a: &ResolvedAu,
    next: &ResolvedAu,
    hole: Option<Hole>,
    stream: Option<(u64, u64)>,
    counts: &[LostCount],
    stamps: &[(Option<u64>, Option<u64>)],
    fields: u8,
) -> Vec<LostPicture> {
    let seen_at = a.hole.map(|h| (h.offset, h.packet)).or(stream);
    let end = hole.map_or(a.end.packet_offset, |h| h.end.packet_offset);
    // Si l'image d'avant garde des octets reçus après la perte, une position située parmi eux lui serait
    // ôtée : c'est alors celle de l'image suivante.
    let (offset, packet) = seen_at
        .filter(|s| s.0 > end)
        .unwrap_or((next.start.packet_offset, next.packet_index));
    let at = EsPos {
        packet_offset: offset,
        skip: 0,
    };
    let es = hole.map_or(a.es_end, |h| h.at);
    let total = u32::try_from(counts.len()).unwrap_or(u32::MAX);
    let empty = LostPicture {
        why: LostWhy::Nothing,
        count: LostCount::One,
        packets: a.hole.and(a.lost_packets),
        pts: None,
        dts: None,
        fields,
        es_start: es,
        es_end: es,
        start: at,
        end: at,
        packet_index: packet,
        last_packet: packet,
        offset,
        first_of: None,
        soft: false,
    };
    let mut out: Vec<LostPicture> = counts
        .iter()
        .zip(stamps)
        .map(|(&count, &(pts, dts))| LostPicture {
            count,
            pts,
            dts,
            ..empty
        })
        .collect();
    if let Some(first) = out.first_mut() {
        first.first_of = Some(total);
    }
    if let (Some(last), Some((start, packet_index))) = (out.last_mut(), hole.and_then(|h| h.tail)) {
        *last = LostPicture {
            why: LostWhy::PesStart,
            es_end: a.es_end,
            start,
            end: a.end,
            packet_index,
            last_packet: a.last_packet,
            ..*last
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_core::CountDoubt::{ClockBreak, UnequalDurations, VariableRate};
    use ma_trace::covers;

    /// Discontinuités déclarées sans image entre elles : celle d'un segment absent reste dite, à son offset.
    #[covers("SEG.MISSING.01")]
    #[test]
    fn a_repeated_declaration_keeps_the_absent_segment() {
        for (declared, want) in [
            (
                [(10, false), (20, true), (30, false)],
                vec![(10, false), (20, true)],
            ),
            ([(10, true), (20, false), (30, true)], vec![(10, true)]),
            ([(10, false), (20, false), (30, false)], vec![(10, false)]),
        ] {
            let mut gate = Gate::new(0);
            gate.hold(Item::Skip(None));
            for (at, absent) in declared {
                gate.pass(Item::Declared(at, absent), &mut Vec::new());
            }
            let held: Vec<_> = gate
                .queue
                .iter()
                .filter_map(|h| match h.item {
                    Item::Declared(at, absent) => Some((at, absent)),
                    _ => None,
                })
                .collect();
            assert_eq!(held, want, "{declared:?}");
        }
    }

    fn missing(steps: &[i64], interval: i64, known: u32, broken: bool) -> Missing {
        missing_per(1, steps, interval, known, broken)
    }

    #[covers("LOST.PIC.03")]
    #[test]
    fn counts() {
        use Missing::{About, Exactly, None, Unknown};
        let s = [3600; 8];
        assert_eq!(missing(&s, 3600, 0, false), None);
        assert_eq!(missing(&s, 7200, 0, false), Exactly(1));
        assert_eq!(missing(&s, 14_400, 0, false), Exactly(3));
        assert_eq!(missing(&s, 7200, 1, false), None);
        assert_eq!(missing(&s, 900_000, 0, false), Exactly(249));
        assert_eq!(missing(&s, 903_600, 0, false), About(250));
        assert_eq!(missing(&s, 7200, 0, true), Unknown(ClockBreak));
        assert_eq!(missing(&s, -5, 0, false), Unknown(ClockBreak));
        // 3:2.
        let film = [3003, 4505, 3003, 4505];
        assert_eq!(missing(&film, 7508, 0, false), Exactly(1));
        assert_eq!(missing(&film, 12_012, 0, false), Unknown(UnequalDurations));
        let vfr = [1500, 3000, 9000, 3600];
        assert_eq!(missing(&vfr, 9000, 0, false), None);
        assert_eq!(missing(&vfr, 18_000, 0, false), Unknown(VariableRate));
        assert_eq!(missing(&[], 7200, 0, false), None);
        // Aucune image sûrement perdue.
        assert_eq!(missing(&s, 8_700, 1, false), None);
        assert_eq!(missing(&s, 8_700, 0, false), Unknown(VariableRate));
        // Une image toutes les 12 s.
        assert_eq!(missing(&[1_080_000; 8], 1_080_000, 0, false), None);
        // 59,94 i/s, début de flux : l'arrondi à 90 kHz n'est pas une image.
        assert_eq!(missing(&[1501], 1502, 0, false), None);
        assert_eq!(missing(&[1501], 3003, 0, false), Exactly(1));
        assert_eq!(missing(&[1502], 3003, 0, false), Exactly(1));
        assert_eq!(missing(&[1501, 1502, 1501], 4505, 0, false), Exactly(2));
    }

    /// Horodatages arrondis à la milliseconde (30 i/s) : la cadence est fixe.
    #[covers("LOST.PIC.03")]
    #[test]
    fn ms_rounded_stamps_still_count() {
        let stamps: Vec<i64> = (0..200).map(|i| (i * 1000 + 15) / 30 * 90).collect();
        let steps: Vec<i64> = stamps.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(steps.iter().all(|s| [2970, 3060].contains(s)));
        for first in 0..10 {
            let known = &steps[first..first + 16];
            for n in 0..60 {
                let gap = stamps[first + 17 + n] - stamps[first + 16];
                let want = match u32::try_from(n).unwrap() {
                    0 => Missing::None,
                    n => Missing::Exactly(n),
                };
                assert_eq!(missing(known, gap, 0, false), want, "{first}, {n}");
            }
        }
    }

    #[covers("LOST.PIC.03")]
    #[test]
    fn places_fill_the_grid() {
        let s = 3600;
        // I P B B P B B P : la P de rang 4 et la B de rang 6 manquent.
        let seen = [0, s, 2 * s, 3 * s, 5 * s, 7 * s, 8 * s];
        assert_eq!(places(&seen, s, s, 2), Some(vec![4 * s, 6 * s]));
        // Dans n'importe quel ordre, un PTS répété ne compte qu'une fois.
        let seen = [5 * s, 3 * s, 3 * s, 2 * s];
        assert_eq!(places(&seen, s, s, 1), Some(vec![4 * s]));
        // Une place d'avant le DTS de la 1re manquante n'est à aucune d'elles.
        let seen = [0, 2 * s, 3 * s, 5 * s];
        assert_eq!(places(&seen, 3 * s, s, 1), Some(vec![4 * s]));
        // Horodatages arrondis à la milliseconde.
        assert_eq!(places(&[0, 2970, 9000], 2000, 3000, 1), Some(vec![5985]));
    }

    #[covers("LOST.PIC.03")]
    #[test]
    fn places_refuse_a_wrong_number() {
        let s = 3600;
        let seen = [0, s, 3 * s, 5 * s];
        assert_eq!(places(&seen, s, s, 1), None);
        assert_eq!(places(&seen, s, s, 3), None);
        assert_eq!(places(&seen, s, s, 2), Some(vec![2 * s, 4 * s]));
        // Hors de la grille, écart hostile, rien de lu.
        assert_eq!(places(&[0, s, 2 * s + 1800], s, s, 1), None);
        assert_eq!(places(&[0, 1 << 33], 1, 1, 3), None);
        assert_eq!(places(&[0, 1 << 33], (1 << 33) - 3, 1, 2), None);
        assert_eq!(places(&[], 0, s, 1), None);
        assert_eq!(places(&[0, s], 0, 0, 1), None);
        // Plus rien ne vient : les dernières images présentées peuvent manquer.
        assert_eq!(trailing(&seen, s, s, 3), Some(vec![2 * s, 4 * s, 6 * s]));
        assert_eq!(trailing(&seen, s, s, 1), None);
    }
}
