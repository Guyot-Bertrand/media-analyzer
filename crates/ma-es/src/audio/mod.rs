//! Découpage d'un flux élémentaire audio en trames, par les seuls en-têtes (aucun décodage).
//!
//! Règles communes ([`Framer`]) :
//!
//! - **verrouillage** : hors verrou, un en-tête n'est accepté que si l'en-tête suivant, à
//!   `start + longueur`, est valide et du même type (sauf à `finish`, où la dernière trame n'a pas
//!   de suivant). Verrouillé, l'en-tête attendu à la fin de la trame précédente est accepté s'il
//!   est valide et du même type, sans attendre le suivant : la trame qui précède des octets
//!   parasites est gardée. Exception : une sous-trame dépendante E-AC-3 exige son suivant même
//!   sous verrou (sauf à `finish`), car elle se fusionne sans signal dans la trame courante. Un
//!   en-tête invalide (ou d'un autre type) fait perdre le verrou ;
//! - **octets ignorés** : tout octet qui n'appartient à aucune trame acceptée est compté
//!   ([`AudioFramer::take_skipped`]) ;
//! - **trou** ([`AudioFramer::gap`]) : la trame verrouillée en cours de réception est gardée et
//!   marquée `damaged` ; elle s'étend sur les octets reçus après le trou jusqu'à la trame suivante,
//!   sans dépasser sa fin nominale (`start + longueur`) ; au-delà, les octets sont ignorés et
//!   comptés. Le verrou est perdu ;
//! - **E-AC-3** : une sous-trame dépendante (ou de `substreamid` ≠ 0) est fusionnée dans la
//!   trame qui la précède immédiatement, y compris une trame abîmée par un trou ; une dépendante
//!   orpheline (début de flux, après des octets ignorés) n'est pas une trame : ses octets sont
//!   ignorés et comptés, et elle ne sert jamais de point de verrouillage. Si le flux a déjà
//!   montré une dépendante, un trou juste après une trame en cours de fusion la marque `damaged`
//!   (une dépendante a pu être perdue) ; sans dépendante vue, un trou entre deux trames n'abîme
//!   rien ;
//! - **fin de flux** : une dernière trame verrouillée incomplète est rendue `damaged` ;
//! - **mémoire** : au plus une trame et l'en-tête suivant sont gardés ([`MAX_AUDIO_FRAME_BYTES`]).

mod ac3;
mod adts;
mod latm;
mod mpeg;

use ma_core::AudioCodec;

/// Taille maximale d'une trame (E-AC-3 fusionnée comprise) ; un en-tête qui annonce plus est
/// invalide.
pub const MAX_AUDIO_FRAME_BYTES: usize = 64 << 10;

/// Octets poussés au plus d'un coup dans le tampon : une trame et l'en-tête suivant y tiennent.
const BUFFER_BYTES: usize = MAX_AUDIO_FRAME_BYTES + 64;

/// Trame audio, en octets depuis le premier `push` (les octets perdus d'un trou ne comptent
/// pas) ; `end` est exclusif.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AudioFrame {
    pub start: u64,
    pub end: u64,
    /// Échantillons par canal ; 0 si inconnu (LATM sans configuration).
    pub samples: u32,
    /// Fréquence d'échantillonnage du cœur, en Hz ; 0 : inconnue (LATM sans configuration).
    pub sample_rate: u32,
    /// Trame touchée par un trou ([`AudioFramer::gap`]) ou tronquée en fin de flux.
    pub damaged: bool,
}

/// Découpeur de trames audio en flux.
pub trait AudioFramer: Send {
    /// Pousse les octets suivants du flux ; les trames acceptées sont ajoutées à `out`, dans
    /// l'ordre du flux.
    ///
    /// Une trame peut n'être rendue que lors d'un `push` ultérieur (ou à `finish`) : hors
    /// verrou, elle attend l'en-tête de son successeur ; en E-AC-3, la trame fusionnée attend la
    /// trame indépendante suivante. Une trame se rattache donc aux octets du flux par
    /// [`AudioFrame::start`], jamais par l'appel qui l'a rendue.
    fn push(&mut self, data: &[u8], out: &mut Vec<AudioFrame>);
    /// Des octets ont été perdus avant le prochain `push` : la trame partielle est gardée,
    /// marquée `damaged`, et le découpeur se resynchronise.
    fn gap(&mut self);
    /// Fin du flux : émet les dernières trames.
    fn finish(&mut self, out: &mut Vec<AudioFrame>);
    /// Octets ignorés (resynchronisation) depuis le dernier appel.
    fn take_skipped(&mut self) -> u64;
}

/// Découpeur pour `codec`. AC-3 et E-AC-3 partagent la même syntaxe (`bsid`) : chacun découpe
/// aussi les trames de l'autre. AAC brut (`AudioCodec::Aac`, échantillons MP4) n'a pas de mot de
/// synchronisation (ses octets peuvent imiter celui de l'ADTS) et n'est jamais découpé dans un
/// flux (une trame par échantillon, lue dans les tables) : son découpeur ne rend aucune trame et
/// compte tout ignoré.
#[must_use]
pub fn audio_framer(codec: AudioCodec) -> Box<dyn AudioFramer> {
    match codec {
        AudioCodec::Aac => Box::new(Unframed::default()),
        AudioCodec::AacAdts => Box::new(Framer::new(adts::Adts)),
        AudioCodec::AacLatm => Box::new(Framer::new(latm::Latm::default())),
        AudioCodec::Ac3 | AudioCodec::Eac3 => Box::new(Framer::new(ac3::Ac3)),
        AudioCodec::MpegAudio => Box::new(Framer::new(mpeg::Mpeg)),
    }
}

/// Découpeur d'un codec sans trames dans un flux (AAC brut) : aucune trame, tout ignoré.
#[derive(Debug, Default)]
struct Unframed {
    skipped: u64,
}

impl AudioFramer for Unframed {
    fn push(&mut self, data: &[u8], _out: &mut Vec<AudioFrame>) {
        self.skipped += data.len() as u64;
    }

    fn gap(&mut self) {}

    fn finish(&mut self, _out: &mut Vec<AudioFrame>) {}

    fn take_skipped(&mut self) -> u64 {
        std::mem::take(&mut self.skipped)
    }
}

/// Durée de `samples` échantillons en ticks de 90 kHz : `floor(samples × 90 000 / rate)` ;
/// `None` si `rate` vaut 0 (fréquence inconnue) ou si le résultat dépasse `u64`.
#[must_use]
pub fn ticks_for_samples(samples: u64, sample_rate: u32) -> Option<u64> {
    if sample_rate == 0 {
        return None;
    }
    u64::try_from(u128::from(samples) * 90_000 / u128::from(sample_rate)).ok()
}

/// En-tête de trame lu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    /// Longueur de la trame, en-tête compris.
    pub len: usize,
    pub samples: u32,
    pub sample_rate: u32,
    /// Type : deux en-têtes ne se suivent sous verrou que s'ils ont le même.
    pub key: u32,
    /// E-AC-3 : sous-trame dépendante ou de `substreamid` ≠ 0, fusionnée dans la trame courante.
    pub dependent: bool,
}

/// Syntaxe d'en-tête propre à un codec.
pub(crate) trait Syntax: Send {
    /// Octets nécessaires pour lire un en-tête.
    const HEADER_BYTES: usize;
    /// Vrai si une trame peut commencer par cet octet.
    fn sync_start(b: u8) -> bool;
    /// En-tête au début de `b` (`b.len() >= HEADER_BYTES`), ou `None` s'il est invalide.
    fn header(b: &[u8]) -> Option<Header>;
    /// Trame acceptée : `frame` est la trame entière si elle a été reçue (l'état du codec, la
    /// configuration LATM, peut alors changer), `None` sinon. Rend `(samples, sample_rate)`.
    fn timing(&mut self, h: &Header, _frame: Option<&[u8]>) -> (u32, u32) {
        (h.samples, h.sample_rate)
    }
    /// Vrai si les sous-trames dépendantes sont fusionnées (E-AC-3).
    const MERGES: bool = false;
}

/// Trame abîmée par un trou, en attente de sa fin.
struct Damaged {
    frame: AudioFrame,
    /// Fin nominale (`start + longueur`) : la trame ne s'étend pas au-delà.
    nominal_end: u64,
}

pub(crate) struct Framer<S> {
    syntax: S,
    /// Octets reçus ; `buf[0]` est à l'offset `base`, les octets en attente commencent à
    /// `buf[head]` (le début consommé n'est retiré que par moitiés de tampon : coût amorti
    /// constant même quand les blocs poussés sont petits).
    buf: Vec<u8>,
    head: usize,
    base: u64,
    /// Type verrouillé : l'en-tête attendu en tête de `buf` est de ce type.
    locked: Option<u32>,
    skipped: u64,
    /// E-AC-3 : trame en cours de fusion.
    held: Option<AudioFrame>,
    /// E-AC-3 : le flux a déjà montré une sous-trame dépendante (ou de `substreamid` ≠ 0). Sans
    /// elle, un trou entre deux trames n'abîme rien : un flux sans dépendantes (encodeur `eac3`
    /// de `FFmpeg`) est traité comme MPEG audio.
    seen_dependent: bool,
    damaged: Option<Damaged>,
    /// Trames prêtes, rendues au prochain `push` ou `finish`.
    ready: Vec<AudioFrame>,
}

impl<S: Syntax> Framer<S> {
    fn new(syntax: S) -> Self {
        Self {
            syntax,
            buf: Vec::new(),
            head: 0,
            base: 0,
            locked: None,
            skipped: 0,
            held: None,
            seen_dependent: false,
            damaged: None,
            ready: Vec::new(),
        }
    }

    /// Ignore `n` octets à partir de `at` : ils prolongent la trame abîmée jusqu'à sa fin
    /// nominale, puis sont comptés.
    fn skip(&mut self, at: u64, n: u64) {
        let mut n = n;
        if let Some(d) = &mut self.damaged {
            let absorbed = n.min(d.nominal_end.saturating_sub(at));
            d.frame.end = d.frame.end.max(at + absorbed);
            n -= absorbed;
            if at + absorbed >= d.nominal_end {
                self.close_damaged();
            }
        }
        self.skipped += n;
    }

    fn close_damaged(&mut self) {
        if let Some(d) = self.damaged.take() {
            self.ready.push(d.frame);
        }
    }

    fn flush_held(&mut self) {
        if let Some(h) = self.held.take() {
            self.ready.push(h);
        }
    }

    /// Trame (ou sous-trame) acceptée.
    fn deliver(&mut self, f: AudioFrame, dependent: bool) {
        self.seen_dependent |= dependent;
        if !S::MERGES {
            self.close_damaged();
            self.ready.push(f);
            return;
        }
        // Dépendante qui suit une trame abîmée par un trou : elle en fait partie.
        if dependent
            && let Some(d) = &self.damaged
            && d.frame.end == f.start
            && f.end - d.frame.start <= MAX_AUDIO_FRAME_BYTES as u64
            && let Some(d) = self.damaged.take()
        {
            self.flush_held();
            self.held = Some(AudioFrame {
                end: f.end,
                ..d.frame
            });
            return;
        }
        self.close_damaged();
        if let Some(h) = &mut self.held
            && dependent
            && h.end == f.start
            && f.end - h.start <= MAX_AUDIO_FRAME_BYTES as u64
        {
            h.end = f.end;
            h.damaged |= f.damaged;
            return;
        }
        if dependent {
            // Orpheline (filtrée par `process` et `gap`, gardé par prudence) : ignorée.
            self.skip(f.start, f.end - f.start);
            return;
        }
        self.flush_held();
        self.held = Some(f);
    }

    /// Vrai si une sous-trame dépendante `[at, end)` se fusionne dans la trame qui la précède
    /// (trame en cours de fusion ou trame abîmée par un trou, contiguë, et la trame fusionnée
    /// reste ≤ [`MAX_AUDIO_FRAME_BYTES`]). Sinon elle est orpheline : son instant appartient à une
    /// trame indépendante absente, et elle n'est pas une trame.
    fn joins(&self, at: u64, end: u64) -> bool {
        let max = MAX_AUDIO_FRAME_BYTES as u64;
        self.held
            .is_some_and(|h| h.end == at && end - h.start <= max)
            || self
                .damaged
                .as_ref()
                .is_some_and(|d| d.frame.end == at && end - d.frame.start <= max)
    }

    /// En-tête valide au début de `b`, de longueur plausible.
    fn header(b: &[u8]) -> Option<Header> {
        S::header(b).filter(|h| (S::HEADER_BYTES..=MAX_AUDIO_FRAME_BYTES).contains(&h.len))
    }

    /// Octets en attente.
    fn pending(&self) -> &[u8] {
        &self.buf[self.head..]
    }

    /// Découpe les octets en attente autant que possible ; `finishing` : aucun octet ne suivra.
    fn process(&mut self, finishing: bool) {
        let hb = S::HEADER_BYTES;
        let mut pos = self.head;
        while pos < self.buf.len() {
            let at = self.base + pos as u64;
            let rest = &self.buf[pos..];
            if !S::sync_start(rest[0]) {
                let n = rest
                    .iter()
                    .position(|&b| S::sync_start(b))
                    .unwrap_or(rest.len());
                self.locked = None;
                self.skip(at, n as u64);
                pos += n;
                continue;
            }
            if rest.len() < hb {
                if finishing {
                    self.skip(at, rest.len() as u64);
                    pos = self.buf.len();
                }
                break;
            }
            let Some(h) = Self::header(rest) else {
                self.locked = None;
                self.skip(at, 1);
                pos += 1;
                continue;
            };
            // Dépendante orpheline : jamais une trame, ni un point de verrouillage (un en-tête
            // parasite qui annonce une longue dépendante avalerait sinon les vraies trames).
            if S::MERGES && h.dependent && !self.joins(at, at + h.len as u64) {
                self.locked = None;
                self.skip(at, 1);
                pos += 1;
                continue;
            }
            let locked = self.locked == Some(h.key);
            if rest.len() < h.len {
                if finishing {
                    let n = rest.len();
                    if locked {
                        let (samples, sample_rate) = self.syntax.timing(&h, None);
                        let f = AudioFrame {
                            start: at,
                            end: at + n as u64,
                            samples,
                            sample_rate,
                            damaged: true,
                        };
                        self.deliver(f, h.dependent);
                    } else {
                        self.skip(at, n as u64);
                    }
                    pos = self.buf.len();
                }
                break;
            }
            // Une sous-trame dépendante exige son suivant même sous verrou : contiguë à la trame
            // courante, un en-tête parasite s'y fusionnerait sans signal et avalerait les vraies
            // trames qu'il recouvre.
            if !locked || (S::MERGES && h.dependent) {
                let next = &rest[h.len..];
                if next.len() < hb {
                    if !finishing {
                        break;
                    }
                } else if Self::header(next).is_none_or(|n| n.key != h.key) {
                    self.locked = None;
                    self.skip(at, 1);
                    pos += 1;
                    continue;
                }
            }
            let (samples, sample_rate) = self.syntax.timing(&h, Some(&rest[..h.len]));
            let f = AudioFrame {
                start: at,
                end: at + h.len as u64,
                samples,
                sample_rate,
                damaged: false,
            };
            self.locked = Some(h.key);
            self.deliver(f, h.dependent);
            pos += h.len;
        }
        self.head = pos;
        if self.head == self.buf.len() || self.head >= BUFFER_BYTES / 2 {
            self.buf.drain(..self.head);
            self.base += self.head as u64;
            self.head = 0;
        }
    }

    fn drain_ready(&mut self, out: &mut Vec<AudioFrame>) {
        out.append(&mut self.ready);
    }
}

impl<S: Syntax> AudioFramer for Framer<S> {
    fn push(&mut self, data: &[u8], out: &mut Vec<AudioFrame>) {
        let mut rest = data;
        while !rest.is_empty() {
            let room = BUFFER_BYTES.saturating_sub(self.pending().len()).max(1);
            let (now, later) = rest.split_at(room.min(rest.len()));
            self.buf.extend_from_slice(now);
            self.process(false);
            rest = later;
        }
        self.drain_ready(out);
    }

    fn gap(&mut self) {
        self.close_damaged();
        let hb = S::HEADER_BYTES;
        let start = self.base + self.head as u64;
        let partial = self
            .locked
            .filter(|_| self.pending().len() >= hb)
            .and_then(|key| Self::header(self.pending()).filter(|h| h.key == key))
            .filter(|h| self.pending().len() < h.len)
            .filter(|h| !S::MERGES || !h.dependent || self.joins(start, start + h.len as u64));
        let n = self.pending().len() as u64;
        if let Some(h) = partial {
            self.seen_dependent |= h.dependent;
            let (samples, sample_rate) = self.syntax.timing(&h, None);
            let mut frame = AudioFrame {
                start,
                end: start + n,
                samples,
                sample_rate,
                damaged: true,
            };
            let nominal_end = start + h.len as u64;
            match self.held.take() {
                // Sous-trame dépendante touchée : c'est la trame fusionnée qui est abîmée.
                Some(held)
                    if S::MERGES
                        && h.dependent
                        && held.end == frame.start
                        && nominal_end - held.start <= MAX_AUDIO_FRAME_BYTES as u64 =>
                {
                    frame.start = held.start;
                    frame.samples = held.samples;
                    frame.sample_rate = held.sample_rate;
                }
                Some(held) => self.ready.push(held),
                None => {}
            }
            self.damaged = Some(Damaged { frame, nominal_end });
        } else {
            // Trou juste après une trame en cours de fusion, dans un flux qui porte des
            // dépendantes : l'une d'elles a pu être perdue.
            if self.seen_dependent
                && let Some(h) = &mut self.held
            {
                h.damaged = true;
            }
            self.skipped += n;
        }
        self.base = start + n;
        self.buf.clear();
        self.head = 0;
        self.locked = None;
    }

    fn finish(&mut self, out: &mut Vec<AudioFrame>) {
        self.process(true);
        self.close_damaged();
        self.flush_held();
        self.drain_ready(out);
    }

    fn take_skipped(&mut self) -> u64 {
        std::mem::take(&mut self.skipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_is_bounded() {
        // Synchro MPEG répétée sans en-tête valide, puis un gros bloc : le tampon reste borné.
        let mut f = Framer::new(mpeg::Mpeg);
        let mut out = Vec::new();
        let big = vec![0xFF_u8; 1 << 20];
        f.push(&big, &mut out);
        assert!(f.buf.capacity() <= 2 * BUFFER_BYTES, "{}", f.buf.capacity());
        assert!(f.pending().len() < 8);
        assert_eq!(f.take_skipped() + f.pending().len() as u64, 1 << 20);
    }
}
