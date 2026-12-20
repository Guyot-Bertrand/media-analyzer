//! Contrôle du PTS (2.5).
//!
//! **PID suivis** (D7) : les flux de genre vidéo ou audio des PMT gardées. Le compteur d'un PID
//! part de la PMT qui le déclare ; un PID qui n'est plus déclaré (ou change de genre) n'est plus
//! suivi. Au paquet PUSI non embrouillé, l'en-tête PES est lu : s'il est coupé, ses
//! [`PES_PREFIX`] premiers octets sont rassemblés sur les paquets suivants du PID (charge
//! utile, non embrouillés). Un PTS remet le compteur à zéro, au paquet PUSI. Un paquet PUSI
//! embrouillé le remet aussi à zéro : le flux est vivant, son PTS illisible.
//!
//! Intervalle d'arrivée (D6) : une occurrence par trou, au premier créneau dont l'arrivée dépasse
//! strictement `dernier + seuil`, avec `since_packet` et `last_pts` (PTS brut sur 33 bits du
//! dernier PES lu). Sans PTS lu depuis la PMT, `tr-pts-absent` (sans `last_pts`).
//!
//! Sans base de temps, 2.5 est « non évaluable ». Mémoire bornée : un état de taille fixe par
//! PID (tableau de 8 192, en-tête en cours de [`PES_PREFIX`] octets) ; coût O(1) par paquet,
//! O(log) par échéance.

use ma_core::{Indicator, IndicatorState, Param};
use ma_store::TrStateRow;
use ma_ts::{PacketHeader, PesError, parse_pes_header};

use crate::analyzer::{Counts, Slot, TrOutput, place};
use crate::config::TrConfig;
use crate::continuity::PIDS;
use crate::messages::{PTS_ABSENT, PTS_REPETITION, occurrence};
use crate::programs::Programs;
use crate::tables::{Deadlines, Key, millis};

/// Octets d'en-tête PES nécessaires au PTS : préfixe, `stream_id`, longueur, drapeaux, longueur
/// de l'en-tête, PTS.
pub(crate) const PES_PREFIX: usize = 14;

/// En-tête PES en cours de rassemblement.
#[derive(Debug, Clone, Copy)]
struct Prefix {
    /// Paquet PUSI.
    since: Slot,
    len: usize,
    buf: [u8; PES_PREFIX],
}

/// Lecture d'un début d'en-tête PES.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    /// Octets manquants.
    More,
    /// En-tête lu : PTS, s'il y en a un.
    Done(Option<u64>),
}

/// PTS d'un début d'en-tête PES (`buf`, au plus [`PES_PREFIX`] octets).
fn read_prefix(buf: &[u8]) -> Read {
    match parse_pes_header(buf) {
        Ok(h) => Read::Done(h.pts),
        Err(PesError::NoStartCode) => Read::Done(None),
        Err(PesError::Truncated) => {
            if buf.len() >= 9 && buf[7] >> 6 < 2 {
                // Pas de PTS annoncé : la suite de l'en-tête n'importe pas.
                Read::Done(None)
            } else if buf.len() >= PES_PREFIX {
                // PTS annoncé, en-tête plus long que le PTS : il suffit de ses 5 octets.
                let mut c = [0u8; PES_PREFIX];
                c.copy_from_slice(&buf[..PES_PREFIX]);
                c[8] = 5;
                Read::Done(parse_pes_header(&c).ok().and_then(|h| h.pts))
            } else {
                Read::More
            }
        }
    }
}

/// État d'un PID (tableau de 8 192).
#[derive(Debug, Clone, Copy, Default)]
struct PidState {
    watched: bool,
    ever: bool,
    /// `checks` : PTS (ou PES embrouillés) vus.
    counts: Counts,
    last_pts: Option<u64>,
    prefix: Option<Prefix>,
}

/// Contrôle du PTS d'une analyse.
pub(crate) struct PtsChecks {
    on: bool,
    limit_ms: u64,
    deadlines: Deadlines,
    pids: Vec<PidState>,
    timebase: bool,
    fired: Vec<(Key, u64)>,
}

impl PtsChecks {
    pub(crate) fn new(cfg: &TrConfig) -> PtsChecks {
        PtsChecks {
            on: cfg.is_enabled(Indicator::Pts),
            limit_ms: millis(cfg.pts_interval),
            deadlines: Deadlines::per_pid(cfg.pts_interval),
            pids: vec![PidState::default(); PIDS],
            timebase: false,
            fired: Vec::new(),
        }
    }

    /// Échéances d'un créneau.
    pub(crate) fn tick(&mut self, slot: Slot, programs: &Programs, out: &mut Vec<TrOutput>) {
        if !self.on || slot.arrival.is_none() {
            return;
        }
        self.timebase = true;
        let mut fired = std::mem::take(&mut self.fired);
        fired.clear();
        self.deadlines.tick(slot.arrival, &mut fired);
        for &(k, since) in &fired {
            let Key::Pid(pid) = k else {
                continue;
            };
            let st = &mut self.pids[usize::from(pid) % PIDS];
            st.counts.errors += 1;
            let limit = Param::UInt(self.limit_ms);
            let since = Param::UInt(since);
            let m = match st.last_pts {
                Some(pts) => occurrence(&PTS_REPETITION, Indicator::Pts)
                    .estimated()
                    .param("limit_ms", limit)
                    .param("since_packet", since)
                    .param("last_pts", Param::UInt(pts)),
                None => occurrence(&PTS_ABSENT, Indicator::Pts)
                    .estimated()
                    .param("limit_ms", limit)
                    .param("since_packet", since),
            };
            out.push(TrOutput::Occurrence {
                indicator: Indicator::Pts,
                message: place(programs, m, slot, Some(pid)),
            });
        }
        self.fired = fired;
    }

    /// `pid` est (ou n'est plus) un flux vidéo ou audio d'une PMT gardée : suivi à partir du
    /// créneau de cette PMT, ou plus du tout.
    pub(crate) fn watch(&mut self, pid: u16, av: bool, slot: Slot) {
        let st = &mut self.pids[usize::from(pid) % PIDS];
        if !self.on || st.watched == av {
            return;
        }
        st.watched = av;
        st.prefix = None;
        if av {
            st.ever = true;
            self.deadlines
                .start(Key::Pid(pid), slot.index, slot.arrival);
        } else {
            self.deadlines.stop(Key::Pid(pid));
        }
    }

    /// Paquet analysé : `payload` manque si le paquet est illisible au-delà de l'en-tête.
    pub(crate) fn packet(&mut self, slot: Slot, header: PacketHeader, payload: Option<&[u8]>) {
        let pid = header.pid;
        let at = usize::from(pid) % PIDS;
        if !self.on || !self.pids[at].watched || header.afc & 1 == 0 {
            return;
        }
        let scrambled = header.scrambling != 0;
        let st = &mut self.pids[at];
        if header.pusi {
            st.prefix = None;
            if scrambled {
                self.reset(pid, slot, None);
                return;
            }
            st.prefix = Some(Prefix {
                since: slot,
                len: 0,
                buf: [0; PES_PREFIX],
            });
        }
        let Some(mut prefix) = st.prefix.take() else {
            return;
        };
        let Some(payload) = payload.filter(|_| !scrambled) else {
            return;
        };
        let n = payload.len().min(PES_PREFIX - prefix.len);
        prefix.buf[prefix.len..prefix.len + n].copy_from_slice(&payload[..n]);
        prefix.len += n;
        match read_prefix(&prefix.buf[..prefix.len]) {
            Read::More => st.prefix = Some(prefix),
            Read::Done(Some(pts)) => self.reset(pid, prefix.since, Some(pts)),
            Read::Done(None) => {}
        }
    }

    /// PES vu au paquet `since` : compteur remis à zéro, PTS retenu s'il est lu.
    fn reset(&mut self, pid: u16, since: Slot, pts: Option<u64>) {
        let st = &mut self.pids[usize::from(pid) % PIDS];
        st.counts.checks += 1;
        if pts.is_some() {
            st.last_pts = pts;
        }
        self.deadlines
            .start(Key::Pid(pid), since.index, since.arrival);
    }

    /// Lignes d'état : 2.5 par PID suivi un jour. Désactivé : une ligne sans PID, `Disabled`.
    pub(crate) fn rows(&self, programs: &Programs, v: &mut Vec<TrStateRow>) {
        let i = Indicator::Pts;
        if !self.on {
            v.push(TrStateRow {
                indicator: i,
                pid: None,
                program: None,
                state: IndicatorState::Disabled,
                checks: 0,
                mean_bps: None,
            });
            return;
        }
        v.extend(
            self.pids
                .iter()
                .zip(0u16..)
                .filter(|(s, _)| s.ever)
                .map(|(s, pid)| TrStateRow {
                    indicator: i,
                    pid: Some(pid),
                    program: programs.program_of(pid),
                    state: if !self.timebase && s.counts.errors == 0 {
                        IndicatorState::NotEvaluable
                    } else {
                        s.counts.state(i)
                    },
                    checks: s.counts.checks,
                    mean_bps: None,
                }),
        );
    }
}

#[cfg(test)]
#[allow(
    clippy::cast_possible_truncation,
    clippy::assert_is_empty,
    clippy::many_single_char_names
)]
mod tests {
    use std::time::Duration;

    use ma_core::{ArrivalSource, Indicator, IndicatorState};
    use ma_ts::testutil::{AfSpec, packet};

    use crate::pcr::tests::{
        AUDIO, NULL, VIDEO, assert_none, first_after, infos, occ, of_pid, run, state, uint,
    };
    use crate::testmux::{SynthKind, SynthProgram, SynthStream};
    use crate::{SynthMux, TrConfig};

    const MS: i64 = 27_000;

    fn payload_start(p: &[u8; 188]) -> usize {
        if p[3] & 0x20 != 0 {
            5 + usize::from(p[4])
        } else {
            4
        }
    }

    /// PTS de l'en-tête PES d'un paquet à PUSI.
    fn pts_of(p: &[u8; 188]) -> Option<u64> {
        if p[1] & 0x40 == 0 {
            return None;
        }
        ma_ts::parse_pes_header(&p[payload_start(p)..]).ok()?.pts
    }

    /// Paquets du PID dont l'arrivée tombe dans `[from, to)` secondes remplacés par des nuls.
    fn cut(m: &SynthMux, p: &mut [[u8; 188]], want: u16, from: f64, to: f64) {
        let (a, b) = ((from * 27e6) as i64, (to * 27e6) as i64);
        for i in of_pid(p, want) {
            if (a..b).contains(&m.arrival(i as u64)) {
                p[i] = packet(NULL, false, 0, None, &[]);
            }
        }
    }

    /// Dernier début de PES du PID avant l'arrivée `before` (s).
    fn last_pes_before(m: &SynthMux, p: &[[u8; 188]], want: u16, before: f64) -> usize {
        let b = (before * 27e6) as i64;
        of_pid(p, want)
            .into_iter()
            .filter(|&i| m.arrival(i as u64) < b && pts_of(&p[i]).is_some())
            .max()
            .expect("PES avant la coupure")
    }

    #[ma_trace::covers("TS.TR2.PTS.01", "RPT.ARRIVAL.01")]
    #[test]
    fn audio_pts_gap_800ms_is_an_error_600ms_is_not() {
        let m = SynthMux::new(4_000_000, 4.0);
        let mut p = m.packets();
        // Plus aucun PES audio de 1,0 s à 1,78 s : intervalle de PTS de 780 à 804 ms.
        cut(&m, &mut p, AUDIO, 1.0, 1.78);
        let since = last_pes_before(&m, &p, AUDIO, 1.0);
        let (out, a) = run(&p, TrConfig::default());
        let pts = occ(&out, Indicator::Pts);
        assert_eq!(pts.len(), 1, "{pts:?}");
        let e = pts[0];
        assert_eq!(e.id, "tr-pts-repetition");
        assert_eq!(e.arrival_source, Some(ArrivalSource::Estimated));
        assert_eq!(e.pid, Some(AUDIO));
        assert_eq!(e.program, Some(1));
        assert_eq!(uint(e, "limit_ms"), 700);
        assert_eq!(uint(e, "since_packet"), since as u64);
        assert_eq!(uint(e, "last_pts"), pts_of(&p[since]).unwrap());
        assert_eq!(e.packet, Some(first_after(&m, since as u64, 700 * MS)));
        assert_eq!(e.severity, Indicator::Pts.severity());
        assert_eq!(
            state(&a, Indicator::Pts, AUDIO),
            Some(IndicatorState::Warning)
        );
        assert_eq!(
            state(&a, Indicator::Pts, VIDEO),
            Some(IndicatorState::Correct)
        );
        // 600 ms : rien.
        let mut p = m.packets();
        cut(&m, &mut p, AUDIO, 1.0, 1.58);
        let (out, a) = run(&p, TrConfig::default());
        assert_none(&out, Indicator::Pts);
        assert_eq!(
            state(&a, Indicator::Pts, AUDIO),
            Some(IndicatorState::Correct)
        );
    }

    #[ma_trace::covers("RPT.ARRIVAL.01")]
    #[test]
    fn audio_without_pts_counts_from_its_pmt() {
        // Aucun PES audio pendant la première seconde : le compteur part de la PMT.
        let m = SynthMux::new(4_000_000, 2.0);
        let mut p = m.packets();
        cut(&m, &mut p, AUDIO, 0.0, 1.0);
        let pmt = of_pid(&p, 0x1000)[0] as u64;
        let (out, _) = run(&p, TrConfig::default());
        let pts = occ(&out, Indicator::Pts);
        assert_eq!(pts.len(), 1, "{pts:?}");
        assert_eq!(pts[0].id, "tr-pts-absent");
        assert_eq!(pts[0].arrival_source, Some(ArrivalSource::Estimated));
        assert_eq!(uint(pts[0], "since_packet"), pmt);
        assert_eq!(uint(pts[0], "limit_ms"), 700);
    }

    #[test]
    fn subtitle_pid_is_not_pts_checked() {
        let mut prog = SynthProgram::standard(1, 0x1000, VIDEO, AUDIO, 2_000_000);
        prog.streams.push(SynthStream {
            pid: 0x102,
            kind: SynthKind::Subtitles {
                period: Duration::from_millis(1_500),
            },
        });
        let m = SynthMux::builder().program(prog).seconds(4.0).build();
        let (out, a) = run(&m.packets(), TrConfig::default());
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(state(&a, Indicator::Pts, 0x102), None);
        assert_eq!(
            state(&a, Indicator::Pts, AUDIO),
            Some(IndicatorState::Correct)
        );
    }

    #[test]
    fn scrambled_pes_resets_the_pts_timer() {
        let m = SynthMux::new(4_000_000, 3.0);
        let garble = |scramble: bool| {
            let mut p = m.packets();
            let (a, b) = (27_000_000, 2 * 27_000_000);
            for i in of_pid(&p, AUDIO) {
                if (a..b).contains(&m.arrival(i as u64)) {
                    let s = payload_start(&p[i]);
                    p[i][s..].fill(0xFF);
                    if scramble {
                        p[i][3] = (p[i][3] & 0x3F) | 0x80;
                    }
                }
            }
            p
        };
        // Embrouillé : PTS illisible, flux vivant, compteur remis à zéro.
        let (out, a) = run(&garble(true), TrConfig::default());
        assert_none(&out, Indicator::Pts);
        assert_eq!(
            state(&a, Indicator::Pts, AUDIO),
            Some(IndicatorState::Correct)
        );
        // Témoin : les mêmes octets en clair n'ont pas de PTS, d'où une erreur.
        let (out, _) = run(&garble(false), TrConfig::default());
        assert_eq!(occ(&out, Indicator::Pts).len(), 1, "{out:?}");
    }

    #[test]
    fn split_pes_header_is_assembled() {
        // Chaque en-tête PES audio coupé après 8 octets : la suite est dans le paquet suivant.
        let m = SynthMux::new(4_000_000, 3.0);
        let mut p = m.packets();
        let audio = of_pid(&p, AUDIO);
        for w in audio.windows(2) {
            let (i, j) = (w[0], w[1]);
            if pts_of(&p[i]).is_none() {
                continue;
            }
            let s = payload_start(&p[i]);
            let pes: Vec<u8> = p[i][s..].to_vec();
            let cc = p[i][3] & 0x0F;
            p[i] = packet(AUDIO, true, cc, Some(AfSpec::default()), &pes[..8]);
            let next_cc = p[j][3] & 0x0F;
            p[j] = packet(AUDIO, false, next_cc, None, &pes[8..]);
        }
        assert!(pts_of(&p[audio[0]]).is_none(), "en-tête bien coupé");
        let (out, a) = run(&p, TrConfig::default());
        assert_none(&out, Indicator::Pts);
        assert_eq!(
            state(&a, Indicator::Pts, AUDIO),
            Some(IndicatorState::Correct)
        );
        assert!(infos(&out, "tr-no-timebase").is_empty());
    }

    #[test]
    fn disabled_pts_is_not_checked() {
        let m = SynthMux::new(4_000_000, 3.0);
        let mut p = m.packets();
        cut(&m, &mut p, AUDIO, 1.0, 2.0);
        let (out, a) = run(&p, TrConfig::default().with(Indicator::Pts, false));
        assert_none(&out, Indicator::Pts);
        let rows: Vec<_> = a
            .states()
            .into_iter()
            .filter(|r| r.indicator == Indicator::Pts)
            .collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, IndicatorState::Disabled);
    }
}
