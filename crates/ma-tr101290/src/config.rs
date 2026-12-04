//! Réglages de l'analyse TR 101 290 : indicateurs actifs, seuils (valeurs de la norme par défaut)
//! et option TEI.

use std::time::Duration;

use ma_core::Indicator;

/// Sort des paquets portant `transport_error_indicator = 1` (TS.TR.TEI.01, décision D3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeiPolicy {
    /// Les paquets TEI passent par tous les contrôles (défaut : ne rien rater).
    Analyze,
    /// Les paquets TEI ne vont à aucun autre contrôle que 2.1 ; la continuité de leur PID est
    /// ré-ancrée sur le paquet suivant.
    Ignore,
}

/// Plus grande fenêtre effective de la mesure du débit moyen (`TrConfig::mean_rate_window`) :
/// 60 paniers de 10 s. Le panier est borné pour borner le nombre de PCR retenus (un par 10 ms,
/// 6 000 par minute au plus) et donc les sommes exactes de la droite, sans dépassement sur
/// 128 bits.
pub const MAX_MEAN_RATE_WINDOW: Duration = Duration::from_secs(600);

/// Réglages d'une analyse. `enabled` suit l'ordre de [`Indicator::ALL`].
#[derive(Debug, Clone, PartialEq)]
pub struct TrConfig {
    pub enabled: [bool; 13],
    /// 1.3 : intervalle maximal entre deux PAT.
    pub pat_interval: Duration,
    /// 1.5 : intervalle maximal entre deux PMT d'un programme.
    pub pmt_interval: Duration,
    /// 1.6 : silence maximal d'un PID annoncé.
    pub pid_missing: Duration,
    /// 1.6 : surveiller tous les PID d'ES déclarés par une PMT (sous-titres, Teletext, données,
    /// SCTE-35 compris) en plus des PID de PCR. Faux par défaut : seuls les ES vidéo et audio et
    /// les PID de PCR sont surveillés, les services de données étant exclus de la limite de 5 s
    /// (TR 101 290 §5.2.1).
    pub pid_missing_all_streams: bool,
    /// 2.3a : intervalle maximal entre deux PCR.
    pub pcr_interval: Duration,
    /// 2.3b : écart maximal entre deux PCR consécutifs.
    pub pcr_discontinuity: Duration,
    /// 2.4 : écart maximal d'un PCR à la droite de ses voisins, en ns.
    pub pcr_accuracy_ns: u32,
    /// 2.5 : intervalle maximal entre deux PTS.
    pub pts_interval: Duration,
    pub tei: TeiPolicy,
    /// Fenêtre de la mesure informative du débit moyen (2.4), découpée en 60 paniers. Plafonnée
    /// à [`MAX_MEAN_RATE_WINDOW`] (10 min, paniers de 10 s) : une valeur plus grande vaut 10 min,
    /// sans erreur ni message. Une fenêtre de moins de 60 ticks de 27 MHz vaut 60 ticks (paniers
    /// d'un tick au moins).
    pub mean_rate_window: Duration,
}

impl Default for TrConfig {
    /// Valeurs de la norme : PAT et PMT 500 ms, PID manquant 5 s, PCR 40 ms, discontinuité de PCR
    /// 100 ms, précision du PCR 500 ns, PTS 700 ms ; TEI analysé ; débit moyen sur 60 s ; tous les
    /// indicateurs actifs.
    fn default() -> TrConfig {
        TrConfig {
            enabled: [true; 13],
            pat_interval: Duration::from_millis(500),
            pmt_interval: Duration::from_millis(500),
            pid_missing: Duration::from_secs(5),
            pid_missing_all_streams: false,
            pcr_interval: Duration::from_millis(40),
            pcr_discontinuity: Duration::from_millis(100),
            pcr_accuracy_ns: 500,
            pts_interval: Duration::from_millis(700),
            tei: TeiPolicy::Analyze,
            mean_rate_window: Duration::from_secs(60),
        }
    }
}

/// Rang d'un indicateur dans [`Indicator::ALL`] (et dans `TrConfig::enabled`).
fn rank(i: Indicator) -> usize {
    Indicator::ALL.iter().position(|&x| x == i).unwrap_or(0)
}

impl TrConfig {
    /// Valeurs par défaut, tous les indicateurs désactivés.
    #[must_use]
    pub fn all_disabled() -> TrConfig {
        TrConfig {
            enabled: [false; 13],
            ..TrConfig::default()
        }
    }

    /// Active (`on`) ou désactive l'indicateur `i`.
    #[must_use]
    pub fn with(mut self, i: Indicator, on: bool) -> TrConfig {
        self.enabled[rank(i)] = on;
        self
    }

    #[must_use]
    pub fn is_enabled(&self, i: Indicator) -> bool {
        self.enabled[rank(i)]
    }

    /// Forme textuelle (`Debug`) des réglages, enregistrée avec l'analyse.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!("{self:?}")
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ma_core::Indicator;

    use super::*;

    #[test]
    fn defaults_are_the_standard_values() {
        let c = TrConfig::default();
        assert!(Indicator::ALL.iter().all(|&i| c.is_enabled(i)));
        assert_eq!(c.pat_interval, Duration::from_millis(500));
        assert_eq!(c.pmt_interval, Duration::from_millis(500));
        assert_eq!(c.pid_missing, Duration::from_secs(5));
        assert_eq!(c.pcr_interval, Duration::from_millis(40));
        assert_eq!(c.pcr_discontinuity, Duration::from_millis(100));
        assert_eq!(c.pcr_accuracy_ns, 500);
        assert_eq!(c.pts_interval, Duration::from_millis(700));
        assert_eq!(c.tei, TeiPolicy::Analyze);
        assert_eq!(c.mean_rate_window, Duration::from_secs(60));
    }

    #[test]
    fn indicators_switch_one_by_one() {
        let off = TrConfig::all_disabled();
        assert!(Indicator::ALL.iter().all(|&i| !off.is_enabled(i)));
        assert_eq!(off.pat_interval, TrConfig::default().pat_interval);
        for (n, &i) in Indicator::ALL.iter().enumerate() {
            let c = TrConfig::default().with(i, false);
            assert!(!c.is_enabled(i));
            assert!(!c.enabled[n]);
            assert_eq!(c.enabled.iter().filter(|&&e| e).count(), 12);
            assert_eq!(c.clone().with(i, true), TrConfig::default());
        }
    }

    #[test]
    fn text_form_names_every_setting() {
        let t = TrConfig::default()
            .with(Indicator::Continuity, false)
            .to_text();
        for want in [
            "pat_interval",
            "pcr_accuracy_ns: 500",
            "Analyze",
            "enabled",
            "false",
        ] {
            assert!(t.contains(want), "{want} absent de {t}");
        }
        assert_ne!(t, TrConfig::default().to_text());
    }
}
