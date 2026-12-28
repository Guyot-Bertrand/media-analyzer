//! Tailles et débits du T-STD, tirés des limites de niveau et du HRD.

use ma_core::TICKS_PER_SECOND;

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
pub struct HevcLimits {
    /// `BrNalFactor` × `MaxBR` et `BrVclFactor` × `MaxBR`, en bits par seconde.
    pub nal_rate: u64,
    pub vcl_rate: u64,
    /// `CpbNalFactor` × `MaxCPB`, en bits.
    pub nal_cpb: u64,
    /// `BitRate[SchedSelIdx]` du HRD NAL, sinon la valeur par défaut d'E.3.3 (bits par seconde).
    /// `SchedSelIdx` est le `target_schedule_idx` du descripteur de timing, 0 s'il est absent
    /// (H.222.0 §2.6.98), et non `cpb_cnt_minus1` comme en H.264.
    pub bit_rate: u64,
    /// `CpbSize[SchedSelIdx]` du HRD NAL, en bits.
    pub cpb_size: Option<u64>,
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
fn bytes(bits: u128) -> Option<u64> {
    u64::try_from(bits.div_ceil(8)).ok()
}

fn at_rate(rate: u64, num: u128, den: u128) -> Option<u64> {
    u64::try_from((u128::from(rate) * num).div_ceil(den)).ok()
}

/// H.264 et HEVC : seuls les nombres diffèrent.
struct Common {
    max_rate: u64,
    max_cpb: u64,
    rx: u64,
    cpb_size: Option<u64>,
    hrd_managed: bool,
    low_delay: bool,
    still: bool,
}

impl Common {
    fn build(&self) -> Option<TstdParams> {
        let cpb = self.cpb_size.unwrap_or(self.max_cpb);
        if self.max_rate == 0 || self.rx == 0 || cpb == 0 {
            return None;
        }
        let spare = self.max_cpb.checked_sub(cpb)?;
        Some(TstdParams {
            tb_bytes: TB_BYTES,
            rx: self.rx,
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
        })
    }
}

/// Délai maximal : 60 s pour une image fixe.
fn seconds(still: bool, normal: i64) -> i64 {
    TICKS_PER_SECOND * if still { 60 } else { normal }
}

/// `None` : une limite est nulle ou démesurée, ou le buffer déclaré dépasse celui du niveau. La taille
/// de MB n'est alors pas définie, et rien ne se juge.
impl TstdParams {
    /// H.264 (§2.14.3.1). Les limites valent 1 200 × `MaxBR` et 1 200 × `MaxCPB` pour tous les profils.
    #[must_use]
    pub fn avc(l: &AvcLimits) -> Option<TstdParams> {
        Common {
            max_rate: l.max_br.checked_mul(1200)?,
            max_cpb: l.max_cpb.checked_mul(1200)?,
            rx: at_rate(l.bit_rate, 6, 5)?,
            cpb_size: l.cpb_size,
            hrd_managed: l.hrd_managed,
            low_delay: l.low_delay,
            still: l.still,
        }
        .build()
    }

    /// HEVC en une couche (§2.17.2).
    #[must_use]
    pub fn hevc(l: &HevcLimits) -> Option<TstdParams> {
        if l.vcl_rate == 0 {
            return None;
        }
        Common {
            max_rate: l.nal_rate,
            max_cpb: l.nal_cpb,
            rx: at_rate(l.bit_rate, l.nal_rate.into(), l.vcl_rate.into())?,
            cpb_size: l.cpb_size,
            hrd_managed: l.hrd_managed,
            low_delay: l.low_delay,
            still: l.still,
        }
        .build()
    }

    /// MPEG-2 (§2.4.2.4).
    #[must_use]
    pub fn mpeg2(l: &Mpeg2Limits) -> Option<TstdParams> {
        let unused = l.max_vbv.checked_sub(l.vbv_size)?;
        if l.max_rate == 0 || l.vbv_size == 0 || l.declared_rate == 0 {
            return None;
        }
        let (spare, rbx) = if l.high {
            (0, at_rate(l.declared_rate, 21, 20)?.min(l.max_rate))
        } else {
            (unused, l.max_rate)
        };
        Some(TstdParams {
            tb_bytes: TB_BYTES,
            rx: at_rate(l.max_rate, 6, 5)?,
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
        })
    }
}
