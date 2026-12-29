//! Multiplexeur TS de test : chaque paquet arrive à un instant exact, donné avec le flux.
//!
//! Le débit est constant : le paquet de rang `n` commence au tick [`slot_tick`]`(débit, n)` de
//! 27 MHz. Les PCR (PID à part, [`PCR_PID`], 40 ms au plus entre deux) donnent l'instant de
//! l'octet 10 de leur paquet, au tick près. Un intervalle entre deux PCR dont on retire des paquets
//! ([`TstdMux::drop_packets`]) devient un intervalle de débit plus faible : ses paquets restants s'y
//! répartissent, et [`TstdMux::build`] rend ces instants-là.
//!
//! Les horodatages des access units sont écrits tels quels (modulo 2^33) : au testeur de les
//! accorder à l'horloge, qui part de 0 (ou de la base donnée par [`TstdMux::discontinuity_at`]).

use std::collections::BTreeMap;
use std::ops::Range;

use ma_core::{Codec, StampFlags};

/// PID de la vidéo ([`TstdMux::video`]).
pub const VIDEO_PID: u16 = 0x100;
/// PID de l'audio ([`TstdMux::audio`]).
pub const AUDIO_PID: u16 = 0x101;
/// PID du PCR : à part, pour que ses paquets n'entrent pas dans les buffers de la vidéo.
pub const PCR_PID: u16 = 0x1FF;
/// PID de la PMT du programme 1.
pub const PMT_PID: u16 = 0x1000;
/// Durée d'une trame audio, en 90 kHz : 1152 échantillons à 48 kHz.
pub const AUDIO_FRAME: i64 = 2160;

const PACKET: usize = 188;
const NULL_PID: u16 = 0x1FFF;
const TICKS_PER_SECOND: i64 = 27_000_000;
/// Écart maximal entre deux PCR.
const PCR_PERIOD: i64 = TICKS_PER_SECOND / 25;
const PSI_PERIOD: i64 = TICKS_PER_SECOND / 4;
/// Avance des données sur leur horodatage, sans plan.
const VIDEO_LEAD: i64 = TICKS_PER_SECOND / 2;
const AUDIO_LEAD: i64 = TICKS_PER_SECOND / 5;
/// Au-delà, un horodatage passé appartient à la base de temps qui suit la discontinuité.
const STALE: i64 = 10 * TICKS_PER_SECOND;
/// Attente la plus longue d'un horodatage à venir : au-delà, il est faux (le flux serait sans fin).
const MAX_WAIT: i64 = 60 * TICKS_PER_SECOND;
/// Octet du PCR qui date le paquet (dernier bit de `program_clock_reference_base`).
const PCR_BYTE: u64 = 10;
/// Champ d'adaptation d'un PCR : longueur, drapeaux, 6 octets.
const PCR_FIELD: u8 = 8;

/// Access unit à multiplexer ; horodatages en 90 kHz. `stamps` dit ce que son PES en écrit
/// (`FORBIDDEN` : `PTS_DTS_flags` = 01, suivi du DTS s'il est donné ; `TRICK` : champ du mode
/// « trick ») ; sans `OWN_PES`, elle suit la
/// précédente dans le même PES.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestAu {
    pub bytes: Vec<u8>,
    pub pts: i64,
    pub dts: Option<i64>,
    pub stamps: StampFlags,
}

/// Paquet placé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketPlan {
    /// Tick de 27 MHz du 1er octet : un instant de la grille du débit ([`slot_tick`]).
    pub at: i64,
    pub pid: u16,
    /// Octets du champ d'adaptation, longueur comprise ; 0 : aucun. Sur [`PCR_PID`], 8 au moins :
    /// il porte un PCR.
    pub adaptation: u8,
    /// Octets de charge utile : `4 + adaptation + payload` = 188.
    pub payload: usize,
    /// Répète le paquet précédent du PID (même compteur, mêmes octets).
    pub duplicate: bool,
}

/// Tick de 27 MHz du 1er octet du paquet de rang `n` à `rate_bps` (arrondi au plus proche).
#[must_use]
pub fn slot_tick(rate_bps: u64, n: u64) -> i64 {
    byte_tick(rate_bps, n, 0)
}

fn byte_tick(rate_bps: u64, n: u64, byte: u64) -> i64 {
    let bits = (u128::from(n) * PACKET as u128 + u128::from(byte)) * 8;
    let rate = u128::from(rate_bps);
    let t = (bits * u128::from(TICKS_PER_SECOND.unsigned_abs()) + rate / 2) / rate;
    i64::try_from(t).expect("instant hors de i64")
}

/// Trames d'audio à multiplexer.
#[derive(Debug, Clone, Copy)]
struct Audio {
    rate: u32,
    frames: u32,
    drift: i64,
}

/// Voir le module. Les réglages se combinent dans n'importe quel ordre ; [`TstdMux::build`] écrit.
#[derive(Debug, Clone)]
pub struct TstdMux {
    rate: u64,
    video: Option<(Codec, Vec<TestAu>)>,
    plan: Vec<PacketPlan>,
    audio: Option<Audio>,
    discontinuities: BTreeMap<u64, u64>,
    drops: Vec<Range<u64>>,
}

impl TstdMux {
    /// Débit constant, PCR toutes les 40 ms au plus, tables toutes les 250 ms au plus.
    ///
    /// # Panics
    /// Si le débit est nul.
    #[must_use]
    pub fn constant(rate_bps: u64) -> TstdMux {
        assert!(rate_bps > 0, "débit nul");
        TstdMux {
            rate: rate_bps,
            video: None,
            plan: Vec::new(),
            audio: None,
            discontinuities: BTreeMap::new(),
            drops: Vec::new(),
        }
    }

    /// Vidéo, sur [`VIDEO_PID`]. Sans plan pour ce PID, chaque PES part dès que la voie est libre,
    /// 500 ms au plus avant son DTS.
    #[must_use]
    pub fn video(mut self, codec: Codec, aus: Vec<TestAu>) -> TstdMux {
        self.video = Some((codec, aus));
        self
    }

    /// Place des paquets, à leur instant d'avant tout retrait. La vidéo ou l'audio dont le PID est
    /// cité est placé par le plan seul. Les PCR, la PAT et la PMT gardent leur émission périodique
    /// même si le plan cite leur PID : ses paquets s'y ajoutent. Les PCR, les tables et les PID non
    /// cités occupent les places libres, le bourrage le reste.
    #[must_use]
    pub fn place(mut self, plan: Vec<PacketPlan>) -> TstdMux {
        self.plan.extend(plan);
        self
    }

    /// Audio muet, sur [`AUDIO_PID`] : `frames` trames MPEG-1 couche II de 24 ms, une par PES, la 1re
    /// au 1er PTS de la vidéo ; les PTS prennent `drift_ms_per_hour` de retard (d'avance si négatif).
    #[must_use]
    pub fn audio(self, frames: u32, drift_ms_per_hour: i64) -> TstdMux {
        self.audio_at(48_000, frames, drift_ms_per_hour)
    }

    /// [`TstdMux::audio`] à la fréquence `rate` : 48 000 ou 44 100 Hz. Chaque PTS est arrondi au tick
    /// le plus proche.
    ///
    /// # Panics
    /// À une autre fréquence.
    #[must_use]
    pub fn audio_at(mut self, rate: u32, frames: u32, drift_ms_per_hour: i64) -> TstdMux {
        assert!([44_100, 48_000].contains(&rate), "fréquence {rate}");
        self.audio = Some(Audio {
            rate,
            frames,
            drift: drift_ms_per_hour,
        });
        self
    }

    /// Nouvelle base de temps : le 1er octet du paquet `packet` est à l'instant `new_base` (90 kHz).
    /// Le premier PCR à partir de lui l'annonce (`discontinuity_indicator`) ; au paquet 0, c'est
    /// l'origine de l'horloge, sans annonce.
    ///
    /// Un saut non annoncé s'obtient en retirant le PCR annonceur par [`TstdMux::drop_packets`].
    /// Sans plan, une image d'une base n'est reconnue comme telle que si l'horloge recule de plus de
    /// 10 s ou saute loin en avant ; pour deux bases proches, placer la vidéo par un plan, sinon
    /// des images de la 2e base peuvent partir avant la discontinuité.
    #[must_use]
    pub fn discontinuity_at(mut self, packet: u64, new_base: u64) -> TstdMux {
        self.discontinuities.insert(packet, new_base);
        self
    }

    /// Retire des paquets du flux fini ; les rangs, ici et pour les discontinuités, sont ceux
    /// d'avant tout retrait. Les PCR restants gardent leur valeur : les paquets restants entre deux
    /// d'entre eux arrivent donc à d'autres instants, à un débit plus faible.
    #[must_use]
    pub fn drop_packets(mut self, range: Range<u64>) -> TstdMux {
        self.drops.push(range);
        self
    }

    /// Flux, et instant du 1er octet de chaque paquet, en ticks de 27 MHz depuis le début du
    /// flux : les changements de base ([`TstdMux::discontinuity_at`]) n'y paraissent pas. Le flux
    /// finit par un PCR, sauf s'il est retiré.
    ///
    /// Ces instants sont ceux du flux rendu (H.222.0 §2.4.2.3) : interpolés entre deux PCR restants
    /// d'une même base ; au débit de l'intervalle précédent après le dernier PCR d'une base, et la
    /// base suivante continue de là. Avant le premier PCR, sans instant normatif, les paquets
    /// gardent leur place d'avant retrait.
    ///
    /// # Panics
    /// Si le plan est irréalisable : instant hors de la grille, place prise deux fois, tailles
    /// fausses, PES coupé au milieu d'un paquet, octets non placés, aucune place pour un PCR ; ou si un
    /// horodatage est à plus d'une minute de l'horloge.
    #[must_use]
    pub fn build(self) -> (Vec<u8>, Vec<i64>) {
        Writer::new(&self).run()
    }
}

/// PES en attente d'un PID.
#[derive(Debug, Default)]
struct Queue {
    /// (octets, tick de 27 MHz de son horodatage).
    pes: Vec<(Vec<u8>, i64)>,
    /// PES en cours, et ses octets déjà écrits.
    next: usize,
    done: usize,
    lead: i64,
    planned: bool,
}

impl Queue {
    fn left(&self) -> usize {
        self.pes.get(self.next).map_or(0, |p| p.0.len() - self.done)
    }

    /// `n` octets du PES en cours ; `true` : ils le commencent.
    fn take(&mut self, n: usize) -> (bool, Vec<u8>) {
        let start = self.done == 0;
        let bytes = self.pes[self.next].0[self.done..self.done + n].to_vec();
        self.done += n;
        if self.left() == 0 {
            (self.next, self.done) = (self.next + 1, 0);
        }
        (start, bytes)
    }

    /// Le PES en cours peut partir à l'instant `now` de l'horloge du programme.
    fn due(&self, now: i64, more_bases: bool) -> bool {
        let Some((_, at)) = self.pes.get(self.next) else {
            return false;
        };
        assert!(
            self.planned || more_bases || at - now < MAX_WAIT,
            "horodatage à plus d'une minute de l'horloge"
        );
        !self.planned
            && (self.done > 0 || (now >= at - self.lead && !(more_bases && now > at + STALE)))
    }
}

struct Writer<'a> {
    mux: &'a TstdMux,
    plan: BTreeMap<u64, PacketPlan>,
    queues: BTreeMap<u16, Queue>,
    tables: Vec<(u16, Vec<u8>)>,
    cc: BTreeMap<u16, u8>,
    last: BTreeMap<u16, [u8; PACKET]>,
    /// Paquet qui ouvre la base courante, et son instant en ticks de 27 MHz.
    base: (u64, i64),
    announce: bool,
    last_pcr: Option<i64>,
    out: Vec<u8>,
    /// Rang d'avant retrait de chaque paquet écrit.
    ranks: Vec<u64>,
    clocks: Vec<Clock>,
}

/// PCR écrit.
#[derive(Debug, Clone, Copy)]
struct Clock {
    /// Rang dans le flux rendu, et avant retrait.
    kept: usize,
    rank: u64,
    /// Paquet qui ouvre sa base.
    base: u64,
}

/// Instants des paquets écrits, dont `ranks` donne la place d'avant retrait.
fn arrivals(rate: u64, ranks: &[u64], clocks: &[Clock]) -> Vec<i64> {
    let Some(first) = clocks.first() else {
        return ranks.iter().map(|&n| slot_tick(rate, n)).collect();
    };
    // Tick de l'octet `byte` du paquet `k`, compté depuis le PCR `from` ; `step` : places d'avant
    // retrait pour un nombre de paquets restants.
    let tick = |from: &Clock, step: (u64, usize), k: usize, byte: usize| {
        let whole = |n: usize| i128::try_from(n).expect("rang hors de i128");
        let kept = whole(step.1);
        let since = whole((k - from.kept) * PACKET + byte) - i128::from(PCR_BYTE);
        let start = i128::from(from.rank * PACKET as u64 + PCR_BYTE);
        let bytes = start * kept + since * i128::from(step.0);
        let per = i128::from(rate) * kept;
        let t = (bytes * 8 * i128::from(TICKS_PER_SECOND) * 2 + per).div_euclid(2 * per);
        i64::try_from(t).expect("instant hors de i64")
    };
    let pcr_byte = usize::try_from(PCR_BYTE).expect("petit");
    let mut out: Vec<i64> = ranks[..=first.kept]
        .iter()
        .map(|&n| slot_tick(rate, n))
        .collect();
    // `shift` : retard des bases suivantes sur leur place d'avant retrait.
    let (mut step, mut shift) = ((1, 1), 0);
    for (i, from) in clocks.iter().enumerate() {
        let next = clocks.get(i + 1);
        let same = next.filter(|to| to.base == from.base);
        if let Some(to) = same {
            step = (to.rank - from.rank, to.kept - from.kept);
        }
        let last = next.map_or(ranks.len() - 1, |to| to.kept);
        out.extend((from.kept + 1..=last).map(|k| shift + tick(from, step, k, 0)));
        if let (Some(to), None) = (next, same) {
            shift += tick(from, step, to.kept, pcr_byte) - byte_tick(rate, to.rank, PCR_BYTE);
        }
    }
    out
}

impl<'a> Writer<'a> {
    fn new(mux: &'a TstdMux) -> Writer<'a> {
        let mut plan = BTreeMap::new();
        for p in &mux.plan {
            let n = slot_of(mux.rate, p.at);
            assert!(plan.insert(n, *p).is_none(), "paquet {n} placé deux fois");
        }
        let mut queues = BTreeMap::new();
        let mut streams = Vec::new();
        if let Some((codec, aus)) = &mux.video {
            let stream_type = match codec {
                Codec::H264 => 0x1B,
                Codec::Hevc => 0x24,
                Codec::Mpeg2 => 0x02,
            };
            streams.push((stream_type, VIDEO_PID));
            queues.insert(VIDEO_PID, video_queue(aus));
        }
        if let Some(audio) = mux.audio {
            let first = mux
                .video
                .as_ref()
                .and_then(|(_, aus)| aus.first())
                .map_or(90_000, |a| a.pts);
            streams.push((0x03, AUDIO_PID));
            queues.insert(AUDIO_PID, audio_queue(first, audio));
        }
        for (pid, q) in &mut queues {
            q.planned = plan.values().any(|p| p.pid == *pid);
        }
        Writer {
            mux,
            plan,
            queues,
            tables: vec![(0, pat()), (PMT_PID, pmt(&streams))],
            cc: BTreeMap::new(),
            last: BTreeMap::new(),
            base: (0, 0),
            announce: false,
            last_pcr: None,
            out: Vec::new(),
            ranks: Vec::new(),
            clocks: Vec::new(),
        }
    }

    fn run(mut self) -> (Vec<u8>, Vec<i64>) {
        // Tables : la prochaine à écrire, puis l'instant du tour suivant.
        let (mut table, mut psi_at) = (0, 0);
        let mut n = 0;
        loop {
            let at = slot_tick(self.mux.rate, n);
            if let Some(&base) = self.mux.discontinuities.get(&n) {
                let base = i64::try_from(base).expect("base sur 33 bits") * 300;
                (self.base, self.announce) = ((n, base), n > 0);
            }
            let packet = if let Some(p) = self.plan.remove(&n) {
                self.planned(n, &p)
            } else if self.last_pcr.is_none() && table < self.tables.len() {
                // Les tables d'abord : sans elles, le PID du PCR est inconnu.
                table += 1;
                self.table(table - 1)
            } else if self.finished() || self.pcr_needed(n) {
                self.pcr_packet(n, PACKET - 4)
            } else if at >= psi_at + PSI_PERIOD || table < self.tables.len() {
                if table == self.tables.len() {
                    (table, psi_at) = (0, at);
                }
                table += 1;
                self.table(table - 1)
            } else {
                self.content(n)
            };
            if !self.mux.drops.iter().any(|r| r.contains(&n)) {
                if pid_of(&packet) == PCR_PID {
                    self.clocks.push(Clock {
                        kept: self.ranks.len(),
                        rank: n,
                        base: self.base.0,
                    });
                }
                self.out.extend(packet);
                self.ranks.push(n);
            }
            if self.finished() && pid_of(&packet) == PCR_PID {
                let arrivals = arrivals(self.mux.rate, &self.ranks, &self.clocks);
                return (self.out, arrivals);
            }
            n += 1;
        }
    }

    fn finished(&self) -> bool {
        if !self.plan.is_empty() {
            return false;
        }
        for (pid, q) in &self.queues {
            assert!(
                !q.planned || q.left() == 0,
                "PID {pid:#x} : octets non placés"
            );
        }
        self.queues.values().all(|q| q.left() == 0)
    }

    /// Le PCR doit partir maintenant : la place libre suivante est trop tard.
    fn pcr_needed(&self, n: u64) -> bool {
        let Some(last) = self.last_pcr else {
            return true;
        };
        let mut next = n + 1;
        while self.plan.contains_key(&next) {
            next += 1;
        }
        byte_tick(self.mux.rate, next, PCR_BYTE) - last > PCR_PERIOD
    }

    /// Paquet du plan `p`.
    fn planned(&mut self, n: u64, p: &PacketPlan) -> [u8; PACKET] {
        let af = usize::from(p.adaptation);
        assert_eq!(4 + af + p.payload, PACKET, "paquet {n} : tailles fausses");
        if p.pid == PCR_PID {
            assert!(
                p.adaptation >= PCR_FIELD && !p.duplicate,
                "paquet {n} : PCR attendu"
            );
            return self.pcr_packet(n, af);
        }
        if p.duplicate {
            return *self
                .last
                .get(&p.pid)
                .unwrap_or_else(|| panic!("paquet {n} : rien à répéter"));
        }
        let (start, payload) = match self.queues.get_mut(&p.pid) {
            Some(q) => {
                assert!(
                    q.left() >= p.payload,
                    "paquet {n} : charge au-delà de la fin du PES"
                );
                if p.payload == 0 {
                    (false, Vec::new())
                } else {
                    q.take(p.payload)
                }
            }
            None => (false, vec![0xFF; p.payload]),
        };
        self.packet(p.pid, start, &[], &payload)
    }

    fn table(&mut self, k: usize) -> [u8; PACKET] {
        let (pid, section) = self.tables[k].clone();
        // `pointer_field`, section, bourrage.
        let mut payload = vec![0];
        payload.extend(section);
        payload.resize(PACKET - 4, 0xFF);
        self.packet(pid, true, &[], &payload)
    }

    /// PCR du paquet `n`, sur un champ d'adaptation de `af` octets.
    fn pcr_packet(&mut self, n: u64, af: usize) -> [u8; PACKET] {
        let t = byte_tick(self.mux.rate, n, PCR_BYTE);
        let gap = self.last_pcr.map_or(0, |last| t - last);
        assert!(gap <= PCR_PERIOD, "paquet {n} : aucune place pour un PCR");
        self.last_pcr = Some(t);
        let pcr = self.clock(t);
        let (base, ext) = ((pcr / 300) & ((1 << 33) - 1), pcr % 300);
        let v = base << 15 | 0x3F << 9 | ext;
        let mut field = vec![0x10 | u8::from(self.announce) << 7];
        field.extend(&v.to_be_bytes()[2..]);
        self.announce = false;
        self.packet(PCR_PID, false, &field, &vec![0xFF; PACKET - 4 - af])
    }

    /// Horloge du programme à l'instant `t` du flux, sans bouclage.
    fn clock(&self, t: i64) -> i64 {
        self.base.1 + t - slot_tick(self.mux.rate, self.base.0)
    }

    /// Données sans plan (audio d'abord), sinon bourrage.
    fn content(&mut self, n: u64) -> [u8; PACKET] {
        let now = self.clock(slot_tick(self.mux.rate, n));
        let more = self.mux.discontinuities.keys().any(|k| *k > n);
        let due = [AUDIO_PID, VIDEO_PID]
            .into_iter()
            .find(|pid| self.queues.get(pid).is_some_and(|q| q.due(now, more)));
        let Some((pid, q)) = due.and_then(|pid| Some((pid, self.queues.get_mut(&pid)?))) else {
            return self.packet(NULL_PID, false, &[], &[0xFF; PACKET - 4]);
        };
        let (start, payload) = q.take(q.left().min(PACKET - 4));
        self.packet(pid, start, &[], &payload)
    }

    /// Paquet : `field` (drapeaux et champs) en tête du champ d'adaptation, que le bourrage complète.
    fn packet(&mut self, pid: u16, start: bool, field: &[u8], payload: &[u8]) -> [u8; PACKET] {
        let at = PACKET - payload.len();
        let mut p = [0xFF; PACKET];
        let [hi, lo] = pid.to_be_bytes();
        p[..3].copy_from_slice(&[0x47, u8::from(start) << 6 | hi, lo]);
        p[3] = u8::from(at > 4) << 5 | u8::from(!payload.is_empty()) << 4;
        if at > 4 {
            p[4] = u8::try_from(at - 5).expect("champ d'adaptation");
        }
        if at > 5 {
            p[5] = 0;
            p[5..5 + field.len()].copy_from_slice(field);
        }
        p[at..].copy_from_slice(payload);
        if pid != NULL_PID {
            // Un paquet sans charge utile garde le compteur du précédent.
            let cc = self.cc.entry(pid).or_insert(0x0F);
            *cc = cc.wrapping_add(u8::from(!payload.is_empty())) & 0x0F;
            p[3] |= *cc;
            self.last.insert(pid, p);
        }
        p
    }
}

/// Rang du paquet qui commence à `at`.
fn slot_of(rate: u64, at: i64) -> u64 {
    let t = u128::try_from(at).expect("instant négatif");
    let den = PACKET as u128 * 8 * u128::from(TICKS_PER_SECOND.unsigned_abs());
    let n = u64::try_from((t * u128::from(rate) + den / 2) / den).expect("instant trop grand");
    assert_eq!(slot_tick(rate, n), at, "instant {at} hors de la grille");
    n
}

fn pid_of(p: &[u8; PACKET]) -> u16 {
    u16::from_be_bytes([p[1] & 0x1F, p[2]])
}

fn video_queue(aus: &[TestAu]) -> Queue {
    let mut pes: Vec<(Vec<u8>, i64)> = Vec::new();
    for a in aus {
        if a.stamps.own_pes() {
            let mut bytes = pes_header(0xE0, 0, a);
            bytes.extend(&a.bytes);
            pes.push((bytes, a.dts.unwrap_or(a.pts) * 300));
        } else {
            let (bytes, _) = pes.last_mut().expect("la 1re access unit ouvre un PES");
            bytes.extend(&a.bytes);
        }
    }
    Queue {
        pes,
        lead: VIDEO_LEAD,
        ..Queue::default()
    }
}

fn audio_queue(first: i64, audio: Audio) -> Queue {
    // MPEG-1 couche II, 32 kb/s, mono ; aucune sous-bande allouée : silence. À 44,1 kHz, jamais de
    // bourrage de trame.
    let (size, sampling) = if audio.rate == 48_000 {
        (96, 0x14)
    } else {
        (104, 0x10)
    };
    let mut frame = vec![0; size];
    frame[..4].copy_from_slice(&[0xFF, 0xFD, sampling, 0xC0]);
    let rate = i64::from(audio.rate);
    let pes = (0..i64::from(audio.frames)).map(|k| {
        let t = (k * 1152 * 90_000 + rate / 2) / rate;
        let pts = first + t + (t * audio.drift).div_euclid(3_600_000);
        let au = TestAu {
            bytes: Vec::new(),
            pts,
            dts: None,
            stamps: StampFlags::PTS.with(StampFlags::OWN_PES),
        };
        let mut bytes = pes_header(0xC0, frame.len() + 8, &au);
        bytes.extend(&frame);
        (bytes, pts * 300)
    });
    Queue {
        pes: pes.collect(),
        lead: AUDIO_LEAD,
        ..Queue::default()
    }
}

/// En-tête PES ; `length` : `PES_packet_length`.
fn pes_header(stream_id: u8, length: usize, au: &TestAu) -> Vec<u8> {
    let dts = |prefix| {
        let dts = au.dts.expect("`stamps` annonce un DTS absent");
        stamp(prefix, dts)
    };
    let s = au.stamps;
    let (flags, stamps) = match (s.forbidden(), s.pts(), s.dts()) {
        (true, false, false) => (1, au.dts.map_or(Vec::new(), |t| stamp(1, t))),
        (false, false, false) => (0, Vec::new()),
        (false, true, false) => (2, stamp(2, au.pts)),
        (false, true, true) => (3, [stamp(3, au.pts), dts(1)].concat()),
        _ => panic!("horodatages contradictoires : {s:?}"),
    };
    let mut h = vec![0, 0, 1, stream_id];
    h.extend(u16::try_from(length).expect("PES trop long").to_be_bytes());
    // Mode « trick » : avance rapide, champ 0, image entière.
    let trick: &[u8] = if s.trick() { &[0] } else { &[] };
    h.extend([0x80, flags << 6 | u8::from(s.trick()) << 3]);
    h.push(u8::try_from(stamps.len() + trick.len()).expect("11 octets au plus"));
    h.extend(stamps);
    h.extend(trick);
    h
}

/// Horodatage de 33 bits et ses marqueurs.
fn stamp(prefix: u8, t: i64) -> Vec<u8> {
    let mut b = vec![prefix << 4 | 1, 0, 1, 0, 1];
    crate::ts_time::write_ts(&mut b, t);
    b
}

fn pat() -> Vec<u8> {
    let [hi, lo] = PMT_PID.to_be_bytes();
    section(0, &[0, 1, 0xE0 | hi, lo])
}

fn pmt(streams: &[(u8, u16)]) -> Vec<u8> {
    let [hi, lo] = PCR_PID.to_be_bytes();
    let mut body = vec![0xE0 | hi, lo, 0xF0, 0];
    for &(stream_type, pid) in streams {
        let [hi, lo] = pid.to_be_bytes();
        body.extend([stream_type, 0xE0 | hi, lo, 0xF0, 0]);
    }
    section(2, &body)
}

/// Section longue d'identifiant 1, version 0.
fn section(table_id: u8, body: &[u8]) -> Vec<u8> {
    let length = u8::try_from(body.len() + 9).expect("section courte");
    let mut s = vec![table_id, 0xB0, length, 0, 1, 0xC1, 0, 0];
    s.extend(body);
    let crc = s.iter().fold(u32::MAX, |crc, &b| {
        (0..8).fold(crc ^ u32::from(b) << 24, |c, _| {
            c << 1 ^ if c >> 31 == 1 { 0x04C1_1DB7 } else { 0 }
        })
    });
    s.extend(crc.to_be_bytes());
    s
}
