//! Tailles et débits du T-STD, tirés des limites de niveau et du HRD.

use ma_core::facts::HrdRate;
use ma_core::{PCR_TOLERANCE, STAMP_TOLERANCE, TICKS_PER_SECOND};

/// Taille de TB, dans tous les cas (H.222.0 §2.4.2.4).
pub const TB_BYTES: u32 = 512;

/// Passage de MB à EB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    /// Méthode par fuite, à `rbx` bits par seconde tant que EB n'est pas plein.
    Leak { rbx: u64 },
    /// Instants fixés par le HRD ou par `vbv_delay` ([`crate::Tstd::schedule`]).
    Schedule,
}

/// Erreur permise par H.222.0 sur les instants reçus, en ticks de 27 MHz : une faute doit la dépasser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tolerance {
    /// Retard d'un octet sur un instant de décodage ou sur un instant déclaré.
    pub late: u32,
    /// Séjour d'une image.
    pub delay: u32,
    /// Durée entre deux arrivées.
    pub span: u32,
}

impl Tolerance {
    /// Instants exacts.
    pub const NONE: Tolerance = Tolerance {
        late: 0,
        delay: 0,
        span: 0,
    };
    /// Instants tirés d'un flux de transport.
    ///
    /// - `late` : [`STAMP_TOLERANCE`] ;
    /// - `delay` : [`PCR_TOLERANCE`] seule, car un DTS tronqué ne peut qu'abréger le séjour ;
    /// - `span` : deux PCR peuvent se tromper de 13,5 ticks en sens contraires.
    pub const STREAM: Tolerance = Tolerance {
        late: STAMP_TOLERANCE,
        delay: PCR_TOLERANCE,
        span: 27,
    };
}

/// Paramètres du modèle. Débits en bits par seconde, tailles en octets, `max_delay` en ticks de 27 MHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TstdParams {
    pub tb_bytes: u32,
    pub rx: u64,
    pub mb_bytes: u64,
    pub eb_bytes: u64,
    pub transfer: Transfer,
    pub max_delay: i64,
    /// MB doit se vider une fois par seconde (MPEG-2 par fuite).
    pub mb_must_empty: bool,
    /// Faible délai déclaré : une image peut manquer dans EB à son instant de décodage.
    pub low_delay: bool,
    /// [`Tolerance::STREAM`] pour un flux reçu.
    pub tolerance: Tolerance,
}

/// H.264 : limites du niveau (tableau A.1) et HRD NAL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AvcLimits {
    /// `MaxBR` et `MaxCPB`, dans l'unité du tableau.
    pub max_br: u64,
    pub max_cpb: u64,
    /// `BitRate[cpb_cnt_minus1]` du HRD NAL, sinon la valeur par défaut d'E.2.2 (bits par seconde).
    pub bit_rate: u64,
    /// `CpbSize[cpb_cnt_minus1]` du HRD NAL, en bits.
    pub cpb_size: Option<u64>,
    /// `hrd_management_valid_flag` = 1.
    pub hrd_managed: bool,
    pub low_delay: bool,
    pub still: bool,
}

/// HEVC : limites du niveau (annexe A) et HRD NAL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HevcLimits<'a> {
    /// `BrNalFactor` × `MaxBR` et `BrVclFactor` × `MaxBR`, en bits par seconde.
    pub nal_rate: u64,
    pub vcl_rate: u64,
    /// `CpbNalFactor` × `MaxCPB`, en bits.
    pub nal_cpb: u64,
    /// Débit par défaut d'E.3.3, en bits par seconde : sans HRD NAL.
    pub default_rate: u64,
    /// CPB du HRD NAL, dans l'ordre de `SchedSelIdx` ; vide sans HRD.
    pub cpbs: &'a [HrdRate],
    /// `target_schedule_idx` du descripteur de timing, s'il est présent.
    pub target: Option<usize>,
    pub hrd_managed: bool,
    pub low_delay: bool,
    pub still: bool,
}

/// MPEG-2 : limites du profil et du niveau (H.262, tableaux 8-13 et 8-14).
#[allow(clippy::struct_excessive_bools)] // faits indépendants, lus dans le flux
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mpeg2Limits {
    /// Débit maximal, en bits par seconde.
    pub max_rate: u64,
    /// `vbv_buffer_size` maximal et déclaré, en bits.
    pub max_vbv: u64,
    pub vbv_size: u64,
    /// Débit déclaré par la séquence, en bits par seconde.
    pub declared_rate: u64,
    /// Niveau High ou High-1440.
    pub high: bool,
    /// Descripteur STD présent, `leak_valid_flag` = 0, `vbv_delay` ≠ 0xFFFF, hors mode « trick ».
    pub vbv_delay: bool,
    pub low_delay: bool,
    pub still: bool,
}

/// `BSmux` + `BSoh`, en bits : 0,004 s et 1/750 s du débit, soit 2/375 s.
fn overhead(rate: u64) -> u128 {
    (u128::from(rate) * 2).div_ceil(375)
}

/// Octets de `bits` (H.222.0 §2.4.2.4, note 2).
fn bytes(bits: u128) -> Result<u64, NoModel> {
    u64::try_from(bits.div_ceil(8)).map_err(|_| NoModel::LevelLimit)
}

fn at_rate(rate: u64, num: u128, den: u128) -> Option<u64> {
    u64::try_from((u128::from(rate) * num).div_ceil(den)).ok()
}

/// Pourquoi il n'y a pas de modèle : rien ne se juge.
///
/// T-STD : les six premières. CPB déclaré ([`crate::Cpb`]) : `NothingDeclared`, `NoClock` et `Extreme`.
/// CPB estimé ([`crate::Assumptions`]) : `LevelLimit`, `UnknownLevel` et `UnknownRate`. DPB
/// ([`crate::Dpb`]) : `DpbTooLarge`, et `UnknownLevel` si rien ne donne sa taille. VBV ([`crate::Vbv`]) :
/// comme le CPB déclaré.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoModel {
    /// Limite du niveau nulle ou démesurée.
    LevelLimit,
    /// Débit ou taille de buffer déclarés nuls.
    NothingDeclared,
    /// Débit déclaré de plus de dix fois celui du niveau : ce n'est pas un débit.
    RateTooHigh,
    /// Buffer déclaré plus grand que celui du niveau : la taille de MB n'est pas définie.
    BufferTooLarge,
    /// HEVC en méthode HRD : `target_schedule_idx` au-delà des CPB déclarés.
    UnknownSchedule,
    /// HEVC par fuite : plusieurs CPB déclarés, et rien ne dit lequel le flux suit (§2.6.98).
    SeveralCpbs,
    /// HRD sans horloge (`num_units_in_tick`, `time_scale`) : ses délais n'ont pas de durée.
    NoClock,
    /// Débit et horloge du HRD sans commune mesure raisonnable : le calcul exact ne tient pas.
    Extreme,
    /// Niveau inconnu, et aucun débit déclaré.
    UnknownLevel,
    /// DPB déclaré de plus de 16 images, le maximum de la norme : `vid-level-dpb` le dit déjà.
    DpbTooLarge,
    /// Ni horodatage ni cadence déclarée : les images n'ont pas d'instant.
    UnknownRate,
}

/// Débit déclaré au plus, en fois celui du niveau : au-delà, ce n'est pas un débit.
const MAX_EXCESS: u64 = 10;

/// H.264 et HEVC : seuls les nombres diffèrent.
struct Common {
    max_rate: u64,
    max_cpb: u64,
    /// Débit déclaré, et facteur de Rx.
    bit_rate: u64,
    factor: (u64, u64),
    cpb_size: Option<u64>,
    hrd_managed: bool,
    low_delay: bool,
    still: bool,
}

impl Common {
    fn build(&self) -> Result<TstdParams, NoModel> {
        let (num, den) = self.factor;
        if self.max_rate == 0 || self.max_cpb == 0 || num == 0 || den == 0 {
            return Err(NoModel::LevelLimit);
        }
        let cpb = self.cpb_size.unwrap_or(self.max_cpb);
        if self.bit_rate == 0 || cpb == 0 {
            return Err(NoModel::NothingDeclared);
        }
        if self.bit_rate > self.max_rate.saturating_mul(MAX_EXCESS) {
            return Err(NoModel::RateTooHigh);
        }
        let rx = at_rate(self.bit_rate, num.into(), den.into()).ok_or(NoModel::RateTooHigh)?;
        let spare = self
            .max_cpb
            .checked_sub(cpb)
            .ok_or(NoModel::BufferTooLarge)?;
        Ok(TstdParams {
            tb_bytes: TB_BYTES,
            rx,
            mb_bytes: bytes(overhead(self.max_rate.max(2_000_000)) + u128::from(spare))?,
            eb_bytes: bytes(cpb.into())?,
            transfer: if self.hrd_managed {
                Transfer::Schedule
            } else {
                Transfer::Leak { rbx: self.max_rate }
            },
            max_delay: seconds(self.still, 10),
            mb_must_empty: false,
            low_delay: self.low_delay,
            tolerance: Tolerance::STREAM,
        })
    }
}

/// Plus long séjour admis d'une image fixe, en ticks de 27 MHz.
pub const STILL_DELAY: i64 = 60 * TICKS_PER_SECOND;

/// Délai maximal.
fn seconds(still: bool, normal: i64) -> i64 {
    if still {
        STILL_DELAY
    } else {
        TICKS_PER_SECOND * normal
    }
}

impl TstdParams {
    /// H.264 (§2.14.3.1). Les limites valent 1 200 × `MaxBR` et 1 200 × `MaxCPB` pour tous les profils.
    ///
    /// # Errors
    ///
    /// Voir [`NoModel`].
    pub fn avc(l: &AvcLimits) -> Result<TstdParams, NoModel> {
        Common {
            max_rate: l.max_br.checked_mul(1200).ok_or(NoModel::LevelLimit)?,
            max_cpb: l.max_cpb.checked_mul(1200).ok_or(NoModel::LevelLimit)?,
            bit_rate: l.bit_rate,
            factor: (6, 5),
            cpb_size: l.cpb_size,
            hrd_managed: l.hrd_managed,
            low_delay: l.low_delay,
            still: l.still,
        }
        .build()
    }

    /// HEVC en une couche (§2.17.2).
    ///
    /// `SchedSelIdx` est le `target_schedule_idx`, ou 0, en méthode HRD seulement (§2.6.98). Par fuite,
    /// le texte ne le fixe pas : entre plusieurs CPB, rien ne dit lequel le flux suit
    /// ([`NoModel::SeveralCpbs`]).
    ///
    /// # Errors
    ///
    /// Voir [`NoModel`].
    pub fn hevc(l: &HevcLimits) -> Result<TstdParams, NoModel> {
        let cpb = match (l.cpbs, l.hrd_managed) {
            ([], _) => None,
            (all, true) => {
                let at = l.target.unwrap_or(0);
                Some(*all.get(at).ok_or(NoModel::UnknownSchedule)?)
            }
            ([only], false) => Some(*only),
            (_, false) => return Err(NoModel::SeveralCpbs),
        };
        Common {
            max_rate: l.nal_rate,
            max_cpb: l.nal_cpb,
            bit_rate: cpb.map_or(l.default_rate, |c| c.bit_rate),
            factor: (l.nal_rate, l.vcl_rate),
            cpb_size: cpb.map(|c| c.cpb_size),
            hrd_managed: l.hrd_managed,
            low_delay: l.low_delay,
            still: l.still,
        }
        .build()
    }

    /// MPEG-2 (§2.4.2.4).
    ///
    /// # Errors
    ///
    /// Voir [`NoModel`].
    pub fn mpeg2(l: &Mpeg2Limits) -> Result<TstdParams, NoModel> {
        if l.max_rate == 0 || l.max_vbv == 0 {
            return Err(NoModel::LevelLimit);
        }
        if l.vbv_size == 0 || l.declared_rate == 0 {
            return Err(NoModel::NothingDeclared);
        }
        let unused = l
            .max_vbv
            .checked_sub(l.vbv_size)
            .ok_or(NoModel::BufferTooLarge)?;
        let (spare, rbx) = if l.high {
            // Trop grand pour se compter : la limite l'emporte.
            let rate = at_rate(l.declared_rate, 21, 20).unwrap_or(u64::MAX);
            (0, rate.min(l.max_rate))
        } else {
            (unused, l.max_rate)
        };
        Ok(TstdParams {
            tb_bytes: TB_BYTES,
            rx: at_rate(l.max_rate, 6, 5).ok_or(NoModel::LevelLimit)?,
            mb_bytes: bytes(overhead(l.max_rate) + u128::from(spare))?,
            eb_bytes: bytes(l.vbv_size.into())?,
            transfer: if l.vbv_delay {
                Transfer::Schedule
            } else {
                Transfer::Leak { rbx }
            },
            max_delay: seconds(l.still, 1),
            mb_must_empty: !l.vbv_delay,
            low_delay: l.low_delay,
            tolerance: Tolerance::STREAM,
        })
    }
}
