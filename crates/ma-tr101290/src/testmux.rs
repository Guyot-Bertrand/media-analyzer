//! Multiplex synthétique pour les tests (feature `testutil`) : flux à débit constant (ou en
//! rafales), déterministe, dont chaque paquet a un instant d'arrivée exact.
//!
//! [`SynthMux::new`] donne le multiplex de la Tâche 7 : PAT et PMT toutes les 100 ms, programme 1
//! (PMT 0x1000), vidéo 0x100 porteuse du PCR toutes les 30 ms, audio 0x101 à PES de 24 ms, et
//! paquets nuls. [`SynthMux::builder`] le rend paramétrable : programmes multiples, période et
//! origine du PCR, programme sans PCR ou PID de PCR dédié, sous-titres, données et PID hors PMT,
//! tables SI (CAT, NIT, SDT, BAT, EIT, TDT, TOT), PMT qui change en cours de flux, débit en
//! rafales.
//!
//! Ordonnancement d'un créneau, à l'instant `t` de son arrivée : un PCR dû passe en premier, puis
//! les paquets en file (PSI, SI, PES audio et sous-titres, données), puis la vidéo selon son
//! débit, sinon un paquet nul. La valeur d'un PCR est `origine + arrivée` de son paquet.

// Champs de bits et compteurs écrits octet par octet : valeurs masquées avant la conversion.
#![allow(clippy::cast_possible_truncation)]

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use ma_core::Pcr;
use ma_ts::crc32_mpeg2;
use ma_ts::testutil::{
    AfSpec, descriptor, packet, pat, pes_bytes_with_id, pes_header, pes_packets, pmt, psi_packets,
    sdt, section,
};

const NULL_PID: u16 = 0x1FFF;
const PACKET_BITS: u128 = 188 * 8;
const TICKS: u128 = 27_000_000;
/// Modulo du PCR (base sur 33 bits × 300).
const PCR_WRAP: u64 = (1 << 33) * 300;
const PTS_MASK: u64 = (1 << 33) - 1;
/// Retard du PTS sur le PCR : 500 ms (90 kHz).
const PTS_DELAY: u64 = 45_000;
/// Une image vidéo toutes les 40 ms.
const FRAME_TICKS: i64 = 1_080_000;
/// Octets d'en-tête d'un PES à PTS seul.
const PES_HEADER_PTS: usize = 14;
const TS_ID: u16 = 1;
const PID_CAT: u16 = 0x0001;
const PID_NIT: u16 = 0x0010;
const PID_SDT: u16 = 0x0011;
const PID_EIT: u16 = 0x0012;
const PID_TDT: u16 = 0x0014;

fn ticks(d: Duration) -> i64 {
    i64::try_from(d.as_nanos() * TICKS / 1_000_000_000).unwrap_or(i64::MAX)
}

/// Genre d'un flux élémentaire synthétique.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SynthKind {
    /// Vidéo H.264 (`stream_type` 0x1B) à `bps` bit/s de paquets ; un début de PES (PTS et DTS)
    /// toutes les 40 ms.
    Video { bps: u64 },
    /// Audio AAC (0x0F) : un PES de `packets` paquets toutes les `period`.
    Audio { period: Duration, packets: u8 },
    /// Sous-titres DVB (0x06, descripteur 0x59) : un PES d'un paquet toutes les `period`.
    Subtitles { period: Duration },
    /// Données privées (0x06 sans descripteur) : un paquet toutes les `period`.
    Data { period: Duration },
}

/// Flux élémentaire d'un programme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SynthStream {
    pub pid: u16,
    pub kind: SynthKind,
}

/// Programme : PMT, PID de PCR (`None` : PMT sans PCR), flux.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SynthProgram {
    pub number: u16,
    pub pmt_pid: u16,
    /// PID porteur du PCR : un flux vidéo du programme (paquets vidéo à PCR), ou un autre PID
    /// (paquets sans charge utile, champ d'adaptation seul).
    pub pcr_pid: Option<u16>,
    pub pmt_version: u8,
    pub streams: Vec<SynthStream>,
}

impl SynthProgram {
    /// Vidéo `video` à `video_bps` (porteuse du PCR) et audio `audio` à un PES de 2 paquets toutes
    /// les 24 ms.
    #[must_use]
    pub fn standard(number: u16, pmt_pid: u16, video: u16, audio: u16, video_bps: u64) -> Self {
        SynthProgram {
            number,
            pmt_pid,
            pcr_pid: Some(video),
            pmt_version: 0,
            streams: vec![
                SynthStream {
                    pid: video,
                    kind: SynthKind::Video { bps: video_bps },
                },
                SynthStream {
                    pid: audio,
                    kind: SynthKind::Audio {
                        period: Duration::from_millis(24),
                        packets: 2,
                    },
                },
            ],
        }
    }
}

/// Tables SI à émettre (période commune `si_period`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "une table par drapeau")]
pub struct SynthSi {
    pub cat: bool,
    pub nit: bool,
    pub sdt: bool,
    pub bat: bool,
    pub eit: bool,
    pub tdt: bool,
    pub tot: bool,
}

impl SynthSi {
    /// Toutes les tables.
    #[must_use]
    pub fn all() -> SynthSi {
        SynthSi {
            cat: true,
            nit: true,
            sdt: true,
            bat: true,
            eit: true,
            tdt: true,
            tot: true,
        }
    }
}

/// Réglages d'un [`SynthMux`].
#[derive(Debug, Clone)]
pub struct SynthMuxBuilder {
    muxrate: u64,
    seconds: f64,
    programs: Vec<SynthProgram>,
    changes: Vec<(i64, SynthProgram)>,
    pcr_period: Duration,
    pcr_origin: u64,
    psi_period: Duration,
    si: SynthSi,
    si_period: Duration,
    extra: Vec<(u16, Duration)>,
    bursts: Option<(Duration, u32)>,
    drift_ppm: i64,
}

impl SynthMuxBuilder {
    /// Débit du multiplex (bit/s) ; 4 Mb/s par défaut.
    #[must_use]
    pub fn muxrate(mut self, bps: u64) -> Self {
        self.muxrate = bps.max(1);
        self
    }

    /// Durée (arrivée du dernier paquet) ; 2 s par défaut.
    #[must_use]
    pub fn seconds(mut self, s: f64) -> Self {
        self.seconds = s;
        self
    }

    /// Ajoute un programme (dans l'ordre de la PAT). Sans programme ajouté, le multiplex porte le
    /// programme de [`SynthMux::new`].
    #[must_use]
    pub fn program(mut self, p: SynthProgram) -> Self {
        self.programs.push(p);
        self
    }

    /// Le programme de même numéro est remplacé par `p` à partir de `at` secondes (sa PMT est
    /// émise aussitôt) : les flux retirés s'arrêtent, les flux ajoutés commencent.
    #[must_use]
    pub fn change_program_at(mut self, at: f64, p: SynthProgram) -> Self {
        let t = ticks(Duration::from_secs_f64(at.max(0.0)));
        self.changes.push((t, p));
        self.changes.sort_by_key(|(t, _)| *t);
        self
    }

    /// Période des PCR (30 ms par défaut).
    #[must_use]
    pub fn pcr_period(mut self, d: Duration) -> Self {
        self.pcr_period = d;
        self
    }

    /// PCR du premier paquet, en ticks de 27 MHz (0 par défaut ; près de 2³³ × 300 pour un
    /// bouclage).
    #[must_use]
    pub fn pcr_origin(mut self, ticks: u64) -> Self {
        self.pcr_origin = ticks % PCR_WRAP;
        self
    }

    /// Période de la PAT et des PMT (100 ms par défaut).
    #[must_use]
    pub fn psi_period(mut self, d: Duration) -> Self {
        self.psi_period = d;
        self
    }

    /// Tables SI émises.
    #[must_use]
    pub fn si(mut self, si: SynthSi) -> Self {
        self.si = si;
        self
    }

    /// Période des tables SI (100 ms par défaut).
    #[must_use]
    pub fn si_period(mut self, d: Duration) -> Self {
        self.si_period = d;
        self
    }

    /// PID hors PMT : un paquet de données toutes les `period`.
    #[must_use]
    pub fn extra_pid(mut self, pid: u16, period: Duration) -> Self {
        self.extra.push((pid, period));
        self
    }

    /// Débit variable : toutes les `period`, le débit passe de `muxrate` à `factor` × `muxrate`
    /// puis revient (phases de même nombre de paquets).
    #[must_use]
    pub fn bursts(mut self, period: Duration, factor: u32) -> Self {
        self.bursts = Some((period, factor.max(1)));
        self
    }

    /// Débit qui dérive lentement : il gagne `ppm` millionièmes par minute d'arrivée (négatif :
    /// il en perd). Le PCR suit l'arrivée, donc la dérive : localement constant, il s'écarte
    /// de la droite d'une minute.
    #[must_use]
    pub fn drift_ppm_per_minute(mut self, ppm: i64) -> Self {
        self.drift_ppm = ppm;
        self
    }

    #[must_use]
    pub fn build(mut self) -> SynthMux {
        if self.programs.is_empty() {
            self.programs.push(SynthProgram::standard(
                1,
                0x1000,
                0x100,
                0x101,
                self.muxrate / 2,
            ));
        }
        let (burst_packets, factor) = match self.bursts {
            Some((d, f)) => {
                // Paquets d'une phase au débit de base, arrondis au plus proche.
                let k = (d.as_nanos() * u128::from(self.muxrate) + 752 * 1_000_000_000)
                    / (1504 * 1_000_000_000);
                (Some(u64::try_from(k).unwrap_or(u64::MAX).max(1)), f)
            }
            None => (None, 1),
        };
        let mut mux = SynthMux {
            spec: self,
            burst_packets,
            factor,
            count: 0,
        };
        let end = ticks(Duration::try_from_secs_f64(mux.spec.seconds).unwrap_or_default());
        // Premier paquet dont l'arrivée atteint la durée (arrivée croissante).
        let (mut lo, mut hi) = (0u64, 1u64);
        while mux.arrival(hi) < end {
            hi *= 2;
        }
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if mux.arrival(mid) < end {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        mux.count = lo;
        mux
    }
}

/// Multiplex synthétique.
#[derive(Debug, Clone)]
pub struct SynthMux {
    spec: SynthMuxBuilder,
    /// Paquets d'une phase de débit (rafales), `None` à débit constant.
    burst_packets: Option<u64>,
    factor: u32,
    count: u64,
}

impl SynthMux {
    /// Multiplex de `seconds` secondes à `muxrate` bit/s : PAT/PMT toutes les 100 ms, vidéo 0x100
    /// (moitié du débit) à PCR toutes les 30 ms, audio 0x101 à PES de 24 ms, paquets nuls.
    #[must_use]
    pub fn new(muxrate: u64, seconds: f64) -> SynthMux {
        SynthMux::builder()
            .muxrate(muxrate)
            .seconds(seconds)
            .build()
    }

    /// Réglages par défaut : ceux de [`SynthMux::new`] (4 Mb/s, 2 s).
    #[must_use]
    pub fn builder() -> SynthMuxBuilder {
        SynthMuxBuilder {
            muxrate: 4_000_000,
            seconds: 2.0,
            programs: Vec::new(),
            changes: Vec::new(),
            pcr_period: Duration::from_millis(30),
            pcr_origin: 0,
            psi_period: Duration::from_millis(100),
            si: SynthSi::default(),
            si_period: Duration::from_millis(100),
            extra: Vec::new(),
            bursts: None,
            drift_ppm: 0,
        }
    }

    /// Nombre de paquets.
    #[must_use]
    pub fn packet_count(&self) -> u64 {
        self.count
    }

    #[must_use]
    pub fn muxrate(&self) -> u64 {
        self.spec.muxrate
    }

    /// Instant d'arrivée du paquet `packet` (ticks de 27 MHz, 0 au premier paquet) ; le PCR d'un
    /// paquet vaut l'origine plus son arrivée.
    #[must_use]
    pub fn arrival(&self, packet: u64) -> i64 {
        let i = u128::from(packet);
        let f = u128::from(self.factor);
        let units = match self.burst_packets {
            None => i * f,
            Some(k) => {
                let k = u128::from(k);
                let (full, r) = (i / (2 * k), i % (2 * k));
                full * (k * f + k) + if r < k { r * f } else { k * f + (r - k) }
            }
        };
        let t = units * PACKET_BITS * TICKS / (u128::from(self.spec.muxrate) * f);
        let t = i128::try_from(t).unwrap_or(i128::MAX);
        // Dérive : durée d'un paquet T₀ × (1 − d × i / N), N paquets par minute, d en ppm ;
        // arrivée T₀ × (i − d × i² / 2N).
        let rate = i128::from(self.spec.muxrate);
        let i2 = i128::try_from(i * i).unwrap_or(i128::MAX);
        let drift = i2
            .saturating_mul(1504 * 27_000_000 * 1504)
            .saturating_mul(i128::from(self.spec.drift_ppm))
            / (rate * rate * 60 * 2_000_000);
        i64::try_from(t - drift).unwrap_or(i64::MAX)
    }

    /// Paquets, un à un (mémoire bornée, pour les longs multiplex).
    pub fn iter(&self) -> impl Iterator<Item = [u8; 188]> + '_ {
        let mut g = Gen::new(self);
        (0..self.count).map(move |i| g.slot(i))
    }

    #[must_use]
    pub fn packets(&self) -> Vec<[u8; 188]> {
        self.iter().collect()
    }

    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        self.iter().flatten().collect()
    }
}

/// État d'un flux élémentaire ou d'un PID hors PMT.
#[derive(Debug, Clone)]
struct StreamState {
    kind: SynthKind,
    due: i64,
    /// Vidéo : crédit en bits × ticks.
    credit: u128,
    /// Vidéo : prochain paquet en début de PES, avec son PTS.
    frame: Option<u64>,
}

/// Générateur des paquets, créneau par créneau.
struct Gen<'a> {
    mux: &'a SynthMux,
    cc: Vec<u8>,
    fifo: VecDeque<[u8; 188]>,
    programs: Vec<SynthProgram>,
    next_change: usize,
    streams: BTreeMap<u16, StreamState>,
    psi_due: i64,
    si_due: i64,
    /// Par programme : prochain PCR et PCR en attente d'émission.
    pcr_due: BTreeMap<u16, (i64, bool)>,
    last_t: i64,
}

impl<'a> Gen<'a> {
    fn new(mux: &'a SynthMux) -> Gen<'a> {
        let mut g = Gen {
            mux,
            cc: vec![0; 8192],
            fifo: VecDeque::new(),
            programs: mux.spec.programs.clone(),
            next_change: 0,
            streams: BTreeMap::new(),
            psi_due: 0,
            si_due: 0,
            pcr_due: BTreeMap::new(),
            last_t: 0,
        };
        g.refresh_streams(0);
        for &(pid, period) in &mux.spec.extra {
            g.streams.entry(pid).or_insert(StreamState {
                kind: SynthKind::Data { period },
                due: 0,
                credit: 0,
                frame: None,
            });
        }
        g
    }

    /// Flux des programmes courants : les états des PID conservés restent, les nouveaux
    /// commencent à `t`, les retirés disparaissent (les PID hors PMT restent).
    fn refresh_streams(&mut self, t: i64) {
        let declared: BTreeMap<u16, SynthKind> = self
            .programs
            .iter()
            .flat_map(|p| p.streams.iter().map(|s| (s.pid, s.kind)))
            .collect();
        let extra: Vec<u16> = self.mux.spec.extra.iter().map(|&(p, _)| p).collect();
        self.streams
            .retain(|pid, _| declared.contains_key(pid) || extra.contains(pid));
        for (pid, kind) in declared {
            self.streams.entry(pid).or_insert(StreamState {
                kind,
                due: t,
                credit: 0,
                frame: None,
            });
        }
        let numbers: Vec<(u16, bool)> = self
            .programs
            .iter()
            .map(|p| (p.number, p.pcr_pid.is_some()))
            .collect();
        self.pcr_due
            .retain(|n, _| numbers.iter().any(|&(m, pcr)| m == *n && pcr));
        for (n, pcr) in numbers {
            if pcr {
                self.pcr_due.entry(n).or_insert((t, false));
            }
        }
    }

    fn next_cc(&mut self, pid: u16) -> u8 {
        let c = &mut self.cc[usize::from(pid) % 8192];
        let v = *c;
        *c = (v + 1) & 0x0F;
        v
    }

    fn push_section(&mut self, pid: u16, s: &[u8]) {
        let first = self.cc[usize::from(pid) % 8192];
        let pk = psi_packets(pid, s, first);
        self.cc[usize::from(pid) % 8192] = (first + pk.len() as u8) & 0x0F;
        self.fifo.extend(pk);
    }

    fn push_pes(&mut self, pid: u16, pes: &[u8]) {
        let first = self.cc[usize::from(pid) % 8192];
        let pk = pes_packets(pid, first, pes, 184);
        self.cc[usize::from(pid) % 8192] = (first + pk.len() as u8) & 0x0F;
        self.fifo.extend(pk);
    }

    fn pts(&self, t: i64) -> u64 {
        let pcr = self.mux.spec.pcr_origin + t.unsigned_abs();
        (pcr / 300 + PTS_DELAY) & PTS_MASK
    }

    fn pcr_value(&self, t: i64) -> Pcr {
        let v = (self.mux.spec.pcr_origin + t.unsigned_abs()) % PCR_WRAP;
        Pcr {
            base: v / 300,
            ext: (v % 300) as u16,
        }
    }

    fn psi(&mut self) {
        let list: Vec<(u16, u16)> = self
            .programs
            .iter()
            .map(|p| (p.number, p.pmt_pid))
            .collect();
        self.push_section(0, &pat(TS_ID, 0, &list));
        for p in self.programs.clone() {
            let subs = descriptor(0x59, &[b'f', b'r', b'a', 0x10, 0, 1, 0, 1]);
            let streams: Vec<(u8, u16, &[u8])> = p
                .streams
                .iter()
                .map(|s| match s.kind {
                    SynthKind::Video { .. } => (0x1B, s.pid, &[][..]),
                    SynthKind::Audio { .. } => (0x0F, s.pid, &[][..]),
                    SynthKind::Subtitles { .. } => (0x06, s.pid, &subs[..]),
                    SynthKind::Data { .. } => (0x06, s.pid, &[][..]),
                })
                .collect();
            let sec = pmt(
                p.number,
                p.pmt_version,
                p.pcr_pid.unwrap_or(NULL_PID),
                &[],
                &streams,
            );
            self.push_section(p.pmt_pid, &sec);
        }
    }

    fn si(&mut self) {
        let si = self.mux.spec.si;
        let loops = [0xF0, 0x00, 0xF0, 0x00];
        if si.cat {
            self.push_section(PID_CAT, &section(0x01, 0xFFFF, 0, &[]));
        }
        if si.nit {
            self.push_section(PID_NIT, &section(0x40, 1, 0, &loops));
        }
        if si.sdt {
            let names: Vec<String> = self
                .programs
                .iter()
                .map(|p| format!("SYNTH {}", p.number))
                .collect();
            let services: Vec<(u16, &str, &str)> = self
                .programs
                .iter()
                .zip(&names)
                .map(|(p, n)| (p.number, "MA", n.as_str()))
                .collect();
            self.push_section(PID_SDT, &sdt(TS_ID, 0, &services));
        }
        if si.bat {
            self.push_section(PID_SDT, &section(0x4A, 1, 0, &loops));
        }
        if si.eit {
            let service = self.programs.first().map_or(1, |p| p.number);
            self.push_section(PID_EIT, &section(0x4E, service, 0, &[0, 1, 0, 1, 0, 0x4E]));
        }
        // Heure fixe : MJD 0xE74A, 12:00:00 en BCD.
        let utc = [0xE7, 0x4A, 0x12, 0x00, 0x00];
        if si.tdt {
            let mut tdt = vec![0x70, 0x70, 0x05];
            tdt.extend(utc);
            self.push_section(PID_TDT, &tdt);
        }
        if si.tot {
            let mut tot = vec![0x73, 0x70, 0x0B];
            tot.extend(utc);
            tot.extend([0xF0, 0x00]);
            let crc = crc32_mpeg2(&tot);
            tot.extend(crc.to_be_bytes());
            self.push_section(PID_TDT, &tot);
        }
    }

    /// Paquets des flux dus à `t` : PES audio et sous-titres, données en file ; débuts d'image
    /// et crédit de la vidéo.
    fn streams_at(&mut self, t: i64) {
        let dt = u128::from((t - self.last_t).unsigned_abs());
        let pts = self.pts(t);
        let pids: Vec<u16> = self.streams.keys().copied().collect();
        for pid in pids {
            let Some(st) = self.streams.get(&pid).cloned() else {
                continue;
            };
            let mut st = st;
            match st.kind {
                SynthKind::Video { bps } => {
                    // Crédit plafonné à 4 paquets : aucune rafale de rattrapage.
                    st.credit = (st.credit + u128::from(bps) * dt).min(4 * PACKET_BITS * TICKS);
                    if t >= st.due {
                        st.frame = Some(pts);
                        st.due += FRAME_TICKS;
                    }
                }
                SynthKind::Audio { period, packets } if t >= st.due => {
                    let len = (usize::from(packets.max(1)) * 184).saturating_sub(PES_HEADER_PTS);
                    self.push_pes(
                        pid,
                        &pes_bytes_with_id(0xC0, Some(pts), None, &vec![0x55; len], 0),
                    );
                    st.due += ticks(period).max(1);
                }
                SynthKind::Subtitles { period } if t >= st.due => {
                    let len = 184 - PES_HEADER_PTS;
                    self.push_pes(
                        pid,
                        &pes_bytes_with_id(0xBD, Some(pts), None, &vec![0x20; len], 0),
                    );
                    st.due += ticks(period).max(1);
                }
                SynthKind::Data { period } if t >= st.due => {
                    let cc = self.next_cc(pid);
                    self.fifo
                        .push_back(packet(pid, false, cc, None, &[0x33; 184]));
                    st.due += ticks(period).max(1);
                }
                _ => {}
            }
            self.streams.insert(pid, st);
        }
    }

    /// Paquet du PID de PCR du programme `number`.
    fn pcr_packet(&mut self, number: u16, t: i64) -> Option<[u8; 188]> {
        let pid = self.programs.iter().find(|p| p.number == number)?.pcr_pid?;
        let pcr = Some(self.pcr_value(t));
        if let Some(st) = self.streams.get(&pid)
            && matches!(st.kind, SynthKind::Video { .. })
        {
            return Some(self.video_packet(pid, pcr));
        }
        // PID de PCR sans vidéo : champ d'adaptation seul, compteur inchangé.
        let cc = self.cc[usize::from(pid) % 8192].wrapping_sub(1) & 0x0F;
        Some(packet(
            pid,
            false,
            cc,
            Some(AfSpec {
                pcr,
                ..AfSpec::default()
            }),
            &[],
        ))
    }

    fn video_packet(&mut self, pid: u16, pcr: Option<Pcr>) -> [u8; 188] {
        let frame = self.streams.get_mut(&pid).and_then(|st| {
            st.credit = st.credit.saturating_sub(PACKET_BITS * TICKS);
            st.frame.take()
        });
        let mut payload = match frame {
            Some(pts) => pes_header(0, Some(pts), Some(pts.wrapping_sub(3_600) & PTS_MASK), 0),
            None => Vec::new(),
        };
        payload.resize(184, 0xAA);
        let af = (pcr.is_some() || frame.is_some()).then_some(AfSpec {
            discontinuity: false,
            random_access: frame.is_some(),
            pcr,
        });
        let cc = self.next_cc(pid);
        packet(pid, frame.is_some(), cc, af, &payload)
    }

    fn slot(&mut self, i: u64) -> [u8; 188] {
        let t = self.mux.arrival(i);
        let mut changed = false;
        while let Some((at, p)) = self.mux.spec.changes.get(self.next_change)
            && *at <= t
        {
            self.next_change += 1;
            match self.programs.iter_mut().find(|q| q.number == p.number) {
                Some(q) => *q = p.clone(),
                None => self.programs.push(p.clone()),
            }
            changed = true;
        }
        if changed {
            self.refresh_streams(t);
            self.psi_due = t;
        }
        if t >= self.psi_due {
            self.psi();
            self.psi_due += ticks(self.mux.spec.psi_period).max(1);
        }
        if self.mux.spec.si != SynthSi::default() && t >= self.si_due {
            self.si();
            self.si_due += ticks(self.mux.spec.si_period).max(1);
        }
        self.streams_at(t);
        self.last_t = t;
        let period = ticks(self.mux.spec.pcr_period).max(1);
        for (due, pending) in self.pcr_due.values_mut() {
            if t >= *due {
                *pending = true;
                *due += period;
            }
        }
        let pending = self.pcr_due.iter().find(|(_, (_, p))| *p).map(|(&n, _)| n);
        if let Some(n) = pending {
            if let Some(e) = self.pcr_due.get_mut(&n) {
                e.1 = false;
            }
            if let Some(p) = self.pcr_packet(n, t) {
                return p;
            }
        }
        if let Some(p) = self.fifo.pop_front() {
            return p;
        }
        let video = self.streams.iter().find_map(|(&pid, st)| {
            (matches!(st.kind, SynthKind::Video { .. }) && st.credit >= PACKET_BITS * TICKS)
                .then_some(pid)
        });
        if let Some(pid) = video {
            return self.video_packet(pid, None);
        }
        packet(NULL_PID, false, 0, None, &[])
    }
}

#[cfg(test)]
#[allow(clippy::cast_sign_loss, clippy::cast_precision_loss)]
mod tests {
    use std::collections::BTreeSet;

    use ma_core::VecSink;
    use ma_ts::{
        PacketFormat, ScannedPacket, Section, SectionAssembler, StreamKind, parse_packet, parse_pmt,
    };

    use super::*;
    use crate::{TrAnalyzer, TrConfig, TrOutput};

    fn pid(p: &[u8; 188]) -> u16 {
        u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])
    }

    /// (paquet, PCR en ticks) de chaque PCR du PID.
    fn pcrs(p: &[[u8; 188]], want: u16) -> Vec<(u64, u64)> {
        p.iter()
            .enumerate()
            .filter(|(_, x)| pid(x) == want)
            .filter_map(|(i, x)| {
                let pcr = parse_packet(x).ok()?.adaptation?.pcr?;
                Some((i as u64, pcr.base * 300 + u64::from(pcr.ext)))
            })
            .collect()
    }

    fn sections(p: &[[u8; 188]], want: u16) -> Vec<Section> {
        let mut asm = SectionAssembler::new(want);
        let mut out = Vec::new();
        let mut sink = VecSink::default();
        for (i, x) in p.iter().enumerate() {
            let sp = ScannedPacket {
                offset: i as u64 * 188,
                index: i as u64,
                packet: parse_packet(x).expect("paquet valide"),
            };
            asm.push(&sp, &mut out, &mut sink);
        }
        assert!(sink.messages.is_empty(), "{:?}", sink.messages);
        out
    }

    /// Analyse sans occurrence ni information : compteurs et tables justes.
    fn assert_clean(m: &SynthMux) {
        let mut a = TrAnalyzer::new(TrConfig::default(), PacketFormat::Ts188);
        let mut out: Vec<TrOutput> = Vec::new();
        let bytes = m.bytes();
        let src = ma_io::testing::MemSource::new(bytes);
        let mut sc = ma_ts::PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
        let mut sink = VecSink::default();
        while let Some(ev) = sc.next_event(&mut sink).unwrap() {
            a.event(&ev, None, &mut out);
        }
        assert!(out.is_empty(), "{out:?}");
        assert!(sink.messages.is_empty(), "{:?}", sink.messages);
    }

    #[test]
    fn new_follows_the_brief() {
        let m = SynthMux::new(4_000_000, 2.0);
        let p = m.packets();
        assert_eq!(p.len() as u64, m.packet_count());
        assert_eq!(m.muxrate(), 4_000_000);
        // 2 s à 4 Mb/s : arrivée du dernier paquet juste avant 2 s.
        assert!(m.arrival(m.packet_count() - 1) < 54_000_000);
        assert!(m.arrival(m.packet_count()) >= 54_000_000);
        assert_eq!(m.arrival(1), 10_152);
        // PCR de 0x100 toutes les 30 ms, égal à l'arrivée du paquet.
        let v = pcrs(&p, 0x100);
        assert_eq!(v[0], (0, 0));
        for &(i, pcr) in &v {
            assert_eq!(pcr, m.arrival(i) as u64);
        }
        for w in v.windows(2) {
            let d = w[1].1 - w[0].1;
            // Un PCR part au premier créneau à partir de son échéance : ± un paquet.
            assert!((810_000 - 10_152..=810_000 + 10_152).contains(&d), "{d}");
        }
        // PAT et PMT toutes les 100 ms ; audio à PES de 24 ms ; paquets nuls.
        assert_eq!(sections(&p, 0).len(), 20);
        let pmts = sections(&p, 0x1000);
        assert_eq!(pmts.len(), 20);
        let pmt = parse_pmt(&pmts[0]).unwrap();
        assert_eq!(pmt.pcr_pid, 0x100);
        assert_eq!(
            pmt.streams.iter().map(|s| s.pid).collect::<Vec<_>>(),
            [0x100, 0x101]
        );
        let audio_starts = p
            .iter()
            .filter(|x| pid(x) == 0x101 && x[1] & 0x40 != 0)
            .count();
        assert_eq!(audio_starts, 84);
        assert!(p.iter().any(|x| pid(x) == NULL_PID));
        let video = p.iter().filter(|x| pid(x) == 0x100).count() as f64;
        assert!((video / p.len() as f64 - 0.5).abs() < 0.02, "{video}");
        assert_eq!(m.bytes().len(), p.len() * 188);
        assert_clean(&m);
    }

    #[test]
    fn builder_makes_programs_si_tables_and_extra_pids() {
        let mut second = SynthProgram::standard(2, 0x1001, 0x200, 0x201, 500_000);
        second.streams.push(SynthStream {
            pid: 0x202,
            kind: SynthKind::Subtitles {
                period: Duration::from_millis(500),
            },
        });
        let m = SynthMux::builder()
            .muxrate(6_000_000)
            .seconds(1.0)
            .program(SynthProgram::standard(1, 0x1000, 0x100, 0x101, 1_000_000))
            .program(second)
            .si(SynthSi::all())
            .extra_pid(0x300, Duration::from_millis(200))
            .build();
        let p = m.packets();
        let pids: BTreeSet<u16> = p.iter().map(pid).collect();
        for want in [
            0, 1, 0x10, 0x11, 0x12, 0x14, 0x100, 0x101, 0x200, 0x201, 0x202, 0x300, 0x1000, 0x1001,
        ] {
            assert!(pids.contains(&want), "{want:#x}");
        }
        let pat = ma_ts::parse_pat(&sections(&p, 0)[0]).unwrap();
        assert_eq!(pat.programs, [(1, 0x1000), (2, 0x1001)]);
        let pmt2 = parse_pmt(&sections(&p, 0x1001)[0]).unwrap();
        let kinds: Vec<StreamKind> = pmt2
            .streams
            .iter()
            .map(|s| ma_ts::stream_kind(s.stream_type, &s.descriptors))
            .collect();
        assert_eq!(kinds[2], StreamKind::Subtitles);
        assert_eq!(pcrs(&p, 0x200).len(), 34);
        // Tables SI : identifiants et CRC.
        for (pid_, ids) in [
            (0x01, vec![0x01]),
            (0x10, vec![0x40]),
            (0x11, vec![0x42, 0x4A]),
            (0x12, vec![0x4E]),
            (0x14, vec![0x70, 0x73]),
        ] {
            let s = sections(&p, pid_);
            assert_eq!(s.len(), 10 * ids.len(), "{pid_:#x}");
            assert_eq!(
                s.iter()
                    .take(ids.len())
                    .map(|x| x.table_id)
                    .collect::<Vec<_>>(),
                ids
            );
            // La TDT n'a pas de CRC ; la TOT en a un.
            assert!(
                s.iter()
                    .all(|x| x.crc_ok && (x.table_id == 0x70 || x.short_crc_ok())),
                "{pid_:#x}"
            );
        }
        assert_eq!(p.iter().filter(|x| pid(x) == 0x202).count(), 2);
        assert_eq!(p.iter().filter(|x| pid(x) == 0x300).count(), 5);
        assert_clean(&m);
    }

    #[test]
    fn pcr_origin_period_and_carriers() {
        // Origine juste avant le bouclage, PCR toutes les 1 ms.
        let origin = PCR_WRAP - 27_000_000;
        let m = SynthMux::builder()
            .seconds(2.0)
            .pcr_origin(origin)
            .pcr_period(Duration::from_millis(1))
            .build();
        let p = m.packets();
        let v = pcrs(&p, 0x100);
        assert_eq!(v[0].1, origin);
        assert!(v.windows(2).any(|w| w[1].1 < w[0].1), "aucun bouclage");
        for &(i, pcr) in &v {
            assert_eq!(pcr, (origin + m.arrival(i) as u64) % PCR_WRAP);
        }
        assert!(v.windows(2).all(|w| (w[1].0 - w[0].0) <= 3));
        // Programme sans PCR, programme à PID de PCR dédié.
        let mut none = SynthProgram::standard(1, 0x1000, 0x100, 0x101, 1_000_000);
        none.pcr_pid = None;
        let mut dedicated = SynthProgram::standard(2, 0x1001, 0x200, 0x201, 1_000_000);
        dedicated.pcr_pid = Some(0x2FF);
        let m = SynthMux::builder().program(none).program(dedicated).build();
        let p = m.packets();
        assert!(pcrs(&p, 0x100).is_empty(), "{:?}", pcrs(&p, 0x100));
        assert!(pcrs(&p, 0x200).is_empty(), "{:?}", pcrs(&p, 0x200));
        let v = pcrs(&p, 0x2FF);
        assert_eq!(v.len(), 67);
        assert!(
            p.iter()
                .filter(|x| pid(x) == 0x2FF)
                .all(|x| x[3] & 0x30 == 0x20)
        );
        assert_eq!(
            parse_pmt(&sections(&p, 0x1000)[0]).unwrap().pcr_pid,
            NULL_PID
        );
        assert_clean(&m);
    }

    #[test]
    fn program_change_switches_streams_and_version() {
        let mut v1 = SynthProgram::standard(1, 0x1000, 0x100, 0x101, 1_000_000);
        v1.pmt_version = 1;
        v1.streams[1] = SynthStream {
            pid: 0x102,
            kind: SynthKind::Data {
                period: Duration::from_millis(50),
            },
        };
        let m = SynthMux::builder().change_program_at(1.0, v1).build();
        let p = m.packets();
        let at = (0..m.packet_count())
            .find(|&i| m.arrival(i) >= 27_000_000)
            .unwrap() as usize;
        assert!(p[..at].iter().any(|x| pid(x) == 0x101));
        assert!(p[at..].iter().all(|x| pid(x) != 0x101));
        assert!(p[..at].iter().all(|x| pid(x) != 0x102));
        assert_eq!(p[at..].iter().filter(|x| pid(x) == 0x102).count(), 20);
        // PMT v1 émise au changement.
        let pmts = sections(&p, 0x1000);
        let first_v1 = pmts.iter().find(|s| s.version == 1).unwrap();
        // Un PCR dû peut passer devant.
        assert!(
            (at as u64..at as u64 + 2).contains(&first_v1.packet),
            "{}",
            first_v1.packet
        );
        assert_eq!(pmts.iter().filter(|s| s.version == 0).count(), 10);
        assert_clean(&m);
    }

    #[test]
    fn bursts_double_the_rate_every_period() {
        let m = SynthMux::builder()
            .muxrate(4_000_000)
            .bursts(Duration::from_millis(200), 2)
            .build();
        // Phase de 200 ms à 4 Mb/s : 532 paquets ; la phase suivante passe 2 fois plus vite.
        let k = 532;
        let slow = m.arrival(1) - m.arrival(0);
        let fast = m.arrival(k + 1) - m.arrival(k);
        assert_eq!(slow, 10_152);
        assert_eq!(fast, 5_076);
        assert_eq!(m.arrival(2 * k + 1) - m.arrival(2 * k), slow);
        // 2 s : 6 paires de phases (1,8 s), puis une phase lente de 200 ms.
        assert_eq!(m.packet_count(), 7 * k + 6 * k);
        let p = m.packets();
        let v = pcrs(&p, 0x100);
        for &(i, pcr) in &v {
            assert_eq!(pcr, m.arrival(i) as u64);
        }
        assert_clean(&m);
    }
}
