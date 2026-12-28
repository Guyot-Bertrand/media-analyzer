//! Délais que portent les SEI `buffering_period` et `pic_timing` d'une image, en unités de la
//! syntaxe : 90 kHz pour les délais initiaux, ticks d'horloge (`ClockTick`) pour les autres.

/// Délai et décalage initiaux d'un CPB, en 90 kHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct InitialDelay {
    /// `initial_cpb_removal_delay` (H.264), `*_initial_cpb_removal_delay` (HEVC).
    pub delay: u32,
    /// `initial_cpb_removal_delay_offset` (H.264), `*_initial_cpb_removal_offset` (HEVC).
    pub offset: u32,
}

/// `buffering_period` (H.264 §D.2.2, H.265 §D.3.2) ; une entrée par `SchedSelIdx`, une liste vide
/// sans le HRD correspondant.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BufferingPeriod {
    pub nal: Vec<InitialDelay>,
    pub vcl: Vec<InitialDelay>,
    /// HEVC : délais alternatifs (`*_initial_alt_cpb_removal_*`), ceux d'une image CRA ou BLA
    /// décodée sans ses images de tête (H.265 §C.2.3) ; vides s'ils ne sont pas écrits.
    pub nal_alt: Vec<InitialDelay>,
    pub vcl_alt: Vec<InitialDelay>,
    /// HEVC : `concatenation_flag`.
    pub concatenation: bool,
    /// HEVC : `au_cpb_removal_delay_delta_minus1` + 1, en ticks.
    pub cpb_removal_delay_delta: Option<u32>,
    /// HEVC : `cpb_delay_offset` et `dpb_delay_offset`, en ticks ; 0 s'ils sont absents. Ils vont
    /// avec les délais alternatifs.
    pub cpb_delay_offset: u32,
    pub dpb_delay_offset: u32,
}

/// Valeurs de timing des SEI d'une image : le 1er message lisible de chaque sorte.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeiTiming {
    pub buffering: Option<BufferingPeriod>,
    /// `cpb_removal_delay` (H.264), `au_cpb_removal_delay_minus1` + 1 (HEVC), en ticks, tel que
    /// codé : la syntaxe le compte modulo 2^longueur (H.264 §D.2.3, H.265 équation D-1).
    pub cpb_removal_delay: Option<u32>,
    /// `dpb_output_delay` (H.264), `pic_dpb_output_delay` (HEVC), en ticks.
    pub dpb_output_delay: Option<u32>,
    /// Un message de timing est là sans pouvoir être lu, ou une SEI coupée pouvait en porter un :
    /// une valeur absente ne prouve alors pas que le flux ne la donne pas.
    pub unreadable: bool,
}

impl SeiTiming {
    /// Ajoute les messages d'une unité SEI suivante de la même image.
    pub fn merge(&mut self, next: SeiTiming) {
        if self.buffering.is_none() {
            self.buffering = next.buffering;
        }
        if self.cpb_removal_delay.is_none() {
            self.cpb_removal_delay = next.cpb_removal_delay;
            self.dpb_output_delay = next.dpb_output_delay;
        }
        self.unreadable |= next.unreadable;
    }
}
