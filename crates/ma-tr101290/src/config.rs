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

/// Réglage refusé par [`TrConfig::validate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TrConfigError {
    /// Durée nulle (`field` : nom du champ de [`TrConfig`]).
    #[error("durée nulle : {field}")]
    ZeroDuration { field: &'static str },
    /// Fenêtre du débit moyen au-delà de [`MAX_MEAN_RATE_WINDOW`].
    #[error("fenêtre du débit moyen au-delà de {max:?}")]
    MeanRateWindowTooLong { max: Duration },
}

/// Réglages d'une analyse. Les indicateurs actifs (dans l'ordre de [`Indicator::ALL`]) se lisent
/// par [`TrConfig::is_enabled`] et se changent par [`TrConfig::with`]. Hors de la crate, le
/// champ privé exclut la syntaxe `..TrConfig::default()` : partir de `TrConfig::default()` et
/// changer les champs voulus.
#[derive(Debug, Clone, PartialEq)]
pub struct TrConfig {
    pub(crate) enabled: [bool; 13],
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
    /// Fenêtre de la mesure informative du débit moyen (2.4), découpée en 60 paniers. Au plus
    /// [`MAX_MEAN_RATE_WINDOW`] (10 min, paniers de 10 s) : une valeur plus grande est refusée par
    /// [`TrConfig::validate`] (l'analyseur, qui ne valide pas, la ramène à 10 min). Une fenêtre
    /// de moins de 60 ticks de 27 MHz vaut 60 ticks (paniers d'un tick au moins).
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

    /// Vérifie les réglages : durées non nulles, fenêtre du débit moyen d'au plus
    /// [`MAX_MEAN_RATE_WINDOW`].
    ///
    /// # Errors
    /// `ZeroDuration` (1er champ nul, dans l'ordre de la structure), `MeanRateWindowTooLong`.
    pub fn validate(&self) -> Result<(), TrConfigError> {
        for (field, d) in self.durations() {
            if d.is_zero() {
                return Err(TrConfigError::ZeroDuration { field });
            }
        }
        if self.mean_rate_window > MAX_MEAN_RATE_WINDOW {
            return Err(TrConfigError::MeanRateWindowTooLong {
                max: MAX_MEAN_RATE_WINDOW,
            });
        }
        Ok(())
    }

    /// Durées des réglages, nommées comme leurs champs, dans l'ordre de la structure.
    fn durations(&self) -> [(&'static str, Duration); 7] {
        [
            ("pat_interval", self.pat_interval),
            ("pmt_interval", self.pmt_interval),
            ("pid_missing", self.pid_missing),
            ("pcr_interval", self.pcr_interval),
            ("pcr_discontinuity", self.pcr_discontinuity),
            ("pts_interval", self.pts_interval),
            ("mean_rate_window", self.mean_rate_window),
        ]
    }

    /// Texte stable des réglages, enregistré avec l'analyse (`begin_run`) : une ligne
    /// `clé=valeur` par réglage, clés triées. Indicateurs : `enabled.<code>` (code de la norme,
    /// `Indicator::code`) ; durées en nanosecondes (`500000000ns`) ; TEI : `analyze` ou `ignore`.
    /// Deux réglages égaux ont le même texte, deux réglages différents des textes différents.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut lines: Vec<(String, String)> = Indicator::ALL
            .iter()
            .zip(self.enabled)
            .map(|(i, on)| (format!("enabled.{}", i.code()), on.to_string()))
            .collect();
        lines.extend(
            self.durations()
                .into_iter()
                .map(|(k, d)| (k.to_owned(), format!("{}ns", d.as_nanos()))),
        );
        lines.push((
            "pid_missing_all_streams".into(),
            self.pid_missing_all_streams.to_string(),
        ));
        lines.push(("pcr_accuracy_ns".into(), self.pcr_accuracy_ns.to_string()));
        lines.push((
            "tei".into(),
            match self.tei {
                TeiPolicy::Analyze => "analyze",
                TeiPolicy::Ignore => "ignore",
            }
            .into(),
        ));
        lines.sort_unstable();
        let mut out = String::new();
        for (k, v) in lines {
            out.push_str(&k);
            out.push('=');
            out.push_str(&v);
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use ma_core::Indicator;
    use proptest::prelude::*;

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
    fn tr_config_validation() {
        assert_eq!(TrConfig::default().validate(), Ok(()));
        for (field, cfg) in [
            (
                "pat_interval",
                TrConfig {
                    pat_interval: Duration::ZERO,
                    ..TrConfig::default()
                },
            ),
            (
                "pmt_interval",
                TrConfig {
                    pmt_interval: Duration::ZERO,
                    ..TrConfig::default()
                },
            ),
            (
                "pid_missing",
                TrConfig {
                    pid_missing: Duration::ZERO,
                    ..TrConfig::default()
                },
            ),
            (
                "pcr_interval",
                TrConfig {
                    pcr_interval: Duration::ZERO,
                    ..TrConfig::default()
                },
            ),
            (
                "pcr_discontinuity",
                TrConfig {
                    pcr_discontinuity: Duration::ZERO,
                    ..TrConfig::default()
                },
            ),
            (
                "pts_interval",
                TrConfig {
                    pts_interval: Duration::ZERO,
                    ..TrConfig::default()
                },
            ),
            (
                "mean_rate_window",
                TrConfig {
                    mean_rate_window: Duration::ZERO,
                    ..TrConfig::default()
                },
            ),
        ] {
            assert_eq!(cfg.validate(), Err(TrConfigError::ZeroDuration { field }));
        }
        let long = TrConfig {
            mean_rate_window: Duration::from_secs(601),
            ..TrConfig::default()
        };
        assert_eq!(
            long.validate(),
            Err(TrConfigError::MeanRateWindowTooLong {
                max: Duration::from_secs(600)
            })
        );
        let max = TrConfig {
            mean_rate_window: MAX_MEAN_RATE_WINDOW,
            ..TrConfig::default()
        };
        assert_eq!(max.validate(), Ok(()));
    }

    fn duration() -> impl Strategy<Value = Duration> {
        prop_oneof![
            (0u64..4).prop_map(Duration::from_nanos),
            (0u64..2_000_000).prop_map(Duration::from_micros),
            any::<u64>().prop_map(Duration::from_nanos),
        ]
    }

    prop_compose! {
        fn config()(
            enabled in proptest::array::uniform13(any::<bool>()),
            d in proptest::array::uniform7(duration()),
            all in any::<bool>(),
            accuracy in prop_oneof![Just(500u32), any::<u32>()],
            ignore in any::<bool>(),
        ) -> TrConfig {
            let mut c = TrConfig {
                pat_interval: d[0],
                pmt_interval: d[1],
                pid_missing: d[2],
                pid_missing_all_streams: all,
                pcr_interval: d[3],
                pcr_discontinuity: d[4],
                pcr_accuracy_ns: accuracy,
                pts_interval: d[5],
                tei: if ignore { TeiPolicy::Ignore } else { TeiPolicy::Analyze },
                mean_rate_window: d[6],
                ..TrConfig::default()
            };
            for (i, on) in Indicator::ALL.into_iter().zip(enabled) {
                c = c.with(i, on);
            }
            c
        }
    }

    proptest! {
        /// Texte stable : égal pour deux réglages égaux, distinct pour deux réglages différents,
        /// une ligne `clé=valeur` par réglage, clés triées.
        #[test]
        fn tr_config_text_is_stable(a in config(), b in config()) {
            let (ta, tb) = (a.to_text(), b.to_text());
            prop_assert_eq!(&ta, &a.clone().to_text());
            prop_assert_eq!(a == b, ta == tb, "{} / {}", ta, tb);
            let keys: Vec<&str> = ta
                .lines()
                .map(|l| l.split_once('=').expect("clé=valeur").0)
                .collect();
            let mut sorted = keys.clone();
            sorted.sort_unstable();
            sorted.dedup();
            prop_assert_eq!(keys, sorted);
        }
    }

    #[test]
    fn text_form_names_every_setting() {
        let t = TrConfig::default()
            .with(Indicator::Continuity, false)
            .to_text();
        for want in [
            "enabled.1.3=true",
            "enabled.1.4=false",
            "mean_rate_window=60000000000ns",
            "pat_interval=500000000ns",
            "pcr_accuracy_ns=500",
            "pid_missing_all_streams=false",
            "tei=analyze",
        ] {
            assert!(t.lines().any(|l| l == want), "{want} absent de {t}");
        }
        assert_eq!(t.lines().count(), 13 + 10);
        assert_ne!(t, TrConfig::default().to_text());
    }
}
