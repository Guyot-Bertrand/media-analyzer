//! Cœur du découpeur : codes de début en flux, unité en cours, AU ouverte.
//!
//! Une unité est jugée quand elle est complète, c'est-à-dire au code de début suivant (ou à la
//! fin du flux). Seuls ses premiers octets sont gardés : la décision ne dépend donc que de ces
//! octets, jamais du découpage des `push`. Chaque unité est lue une fois
//! ([`NalParser::read`]), avant la décision d'ouvrir une AU ; elle est ensuite versée dans
//! l'AU courante ([`NalParser::add`]).
//!
//! Fin d'une unité : en H.264 et HEVC, les zéros qui la suivent (code de début suivant,
//! `trailing_zero_8bits`) n'en font pas partie ; une NAL finit par `rbsp_stop_one_bit`. En
//! MPEG-2, une unité garde ses zéros de fin, qui peuvent être des bits significatifs, sauf les
//! deux du `00 00 01` suivant (F1, comme `cbs_mpeg2` de `FFmpeg`) ; la dernière unité du flux
//! les garde tous. Une unité faite seulement de zéros reste ignorée, comme avant.
//!
//! Perte ([`AuFramer::lose`]) : les octets reçus restent poussés à la suite, mais l'AU ouverte est
//! « entamée ». Entamée et sans tranche, elle est close au délimiteur suivant, ou à l'unité qui
//! ouvre une AU et commence un PES ([`AuFramer::pes_start`]) ; un SPS, un PPS ou une SEI au milieu
//! du PES est à elle. Si un délimiteur l'a ouverte, seul un délimiteur la clôt : une image peut être
//! répartie sur plusieurs PES, le dernier au PTS de la suivante. Sans perte, rien de cela ne joue.

use crate::events::EsEvent;
use crate::startcode::{trailing_dropped, zeros_after};
use crate::{AuBoundary, AuFramer, AuMeta, MAX_PARAM_SET_BYTES};

/// Rôle d'un NAL (ou d'un code de début MPEG-2) dans le découpage en AU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NalKind {
    /// N'ouvre jamais d'AU (bourrage, fin de séquence, SEI suffixe…).
    Other,
    /// Délimiteur d'AU : comme `Opener`, et ferme aussi une AU entamée sans tranche.
    Delimiter,
    /// Ouvre une AU s'il suit une tranche de l'AU courante (SPS, SEI préfixe…).
    Opener,
    /// Première tranche d'une image : ouvre une AU s'il suit une tranche de l'AU courante.
    FirstSlice,
    /// Autre tranche : appartient à l'AU courante.
    Slice,
}

/// Analyse propre à un codec.
pub(crate) trait NalParser: Send {
    /// Octets à garder pour une unité dont le premier octet est `first`.
    fn header_cap(&self, first: u8) -> usize;
    /// Désemballe et lit l'unité une fois (mode rapide), met le contexte à jour, garde le
    /// résultat pour `add`, et rend son rôle. `unit` : ses premiers octets (non vide) ; `len` :
    /// sa taille réelle dans le flux (`unit.len() < len` si elle dépassait `header_cap`) ;
    /// `es_offset` : son 1er octet dans l'ES, après le code de début.
    fn read(&mut self, unit: &[u8], len: u64, es_offset: u64) -> NalKind;
    /// Verse l'unité du dernier `read` dans l'AU courante.
    fn add(&mut self);
    /// Voir [`AuBoundary::start_read`], pour l'AU courante ; `has_slice` : une tranche y a été lue.
    fn start_read(&self, has_slice: bool) -> bool {
        has_slice
    }
    /// Métadonnées de l'AU courante ; l'état de l'AU est remis à zéro (pas les jeux de
    /// paramètres).
    fn take(&mut self) -> AuMeta;
    /// Fin du flux : rend ce qui était retenu (bloc de séquence MPEG-2, événements d'une AU
    /// sans tranche).
    fn end(&mut self);
    /// Événements prêts (voir [`AuFramer::events`]).
    fn events(&mut self, out: &mut Vec<EsEvent>);
    /// Événements perdus, file pleine.
    fn dropped(&self) -> u64;
    /// Voir [`AuFramer::access_from`].
    fn access_from(&mut self, at: u64);
    /// Vrai si un zéro qui précède `00 00 01` est le `zero_byte` d'un code de 4 octets
    /// (H.264, HEVC : il appartient au NAL qui suit). Faux en MPEG-2, où le code fait toujours
    /// 3 octets : les zéros d'avant finissent l'unité précédente.
    fn four_byte_codes(&self) -> bool {
        true
    }
}

/// Unité en cours de réception.
struct Pending {
    /// Offset du code de début (y compris le `zero_byte` d'un code de 4 octets, H.264 et HEVC).
    start: u64,
    /// Offset du 1er octet après `00 00 01`.
    unit_at: u64,
    /// Octets reçus après `00 00 01` (y compris les zéros du code de début suivant).
    len: u64,
    /// Octets gardés au plus dans `Framer::buf`.
    cap: usize,
    /// Rien que des zéros entre le début d'un PES et le code de début.
    at_pes: bool,
    /// Des octets manquent dans l'unité, ou juste après elle.
    lost: bool,
}

/// AU ouverte.
struct OpenAu {
    start: u64,
    has_slice: bool,
    /// Un délimiteur l'a ouverte : la suivante a le sien aussi.
    delimited: bool,
    /// Des octets y manquent.
    lost: bool,
    /// Voir [`AuBoundary::read_at`].
    read_at: Option<u64>,
}

pub(crate) struct Framer<P> {
    parser: P,
    /// Octets poussés depuis le début.
    offset: u64,
    /// Zéros consécutifs juste avant `offset`.
    zeros: u64,
    pending: Option<Pending>,
    /// Premiers octets de l'unité en cours (capacité fixe `MAX_PARAM_SET_BYTES`).
    buf: Vec<u8>,
    au: Option<OpenAu>,
    /// Offset du dernier début de PES signalé.
    pes_at: Option<u64>,
}

impl<P: NalParser> Framer<P> {
    pub(crate) fn new(parser: P) -> Self {
        Self {
            parser,
            offset: 0,
            zeros: 0,
            pending: None,
            buf: Vec::with_capacity(MAX_PARAM_SET_BYTES),
            au: None,
            pes_at: None,
        }
    }

    /// Octets d'en-tête gardés et capacité du tampon.
    #[cfg(test)]
    fn buffered(&self) -> (usize, usize) {
        (self.buf.len(), self.buf.capacity())
    }

    /// Octets d'unité (aucun code de début dedans) : compte, garde le début, suit les zéros.
    fn consume(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Some(p) = &mut self.pending {
            if p.len == 0 {
                p.cap = self.parser.header_cap(bytes[0]).min(MAX_PARAM_SET_BYTES);
            }
            p.len += bytes.len() as u64;
            let room = p.cap.saturating_sub(self.buf.len());
            self.buf.extend_from_slice(&bytes[..room.min(bytes.len())]);
        }
        self.zeros = zeros_after(self.zeros, bytes);
    }

    /// Termine l'unité en cours ; `at_code` : un code de début la suit (sinon, fin du flux).
    fn end_nal(&mut self, at_code: bool, out: &mut Vec<AuBoundary>) {
        let Some(p) = self.pending.take() else {
            return;
        };
        // Unité faite seulement de zéros : ignorée.
        if p.len <= self.zeros {
            return;
        }
        let trailing = trailing_dropped(self.parser.four_byte_codes(), self.zeros, at_code);
        let real = p.len - trailing;
        self.buf
            .truncate(usize::try_from(real).unwrap_or(usize::MAX));
        let kind = self.parser.read(&self.buf, real, p.unit_at);
        let opener = matches!(
            kind,
            NalKind::Delimiter | NalKind::Opener | NalKind::FirstSlice
        );
        let delimiter = kind == NalKind::Delimiter;
        let opens = opener
            && self.au.as_ref().is_none_or(|a| {
                a.has_slice || (a.lost && (delimiter || (p.at_pes && !a.delimited)))
            });
        if opens {
            if let Some(a) = self.au.take() {
                self.close(&a, p.start, out);
            }
            self.au = Some(OpenAu {
                start: p.start,
                has_slice: false,
                delimited: delimiter,
                lost: false,
                read_at: None,
            });
        }
        if let Some(a) = &mut self.au {
            self.parser.add();
            a.has_slice |= matches!(kind, NalKind::FirstSlice | NalKind::Slice);
            a.lost |= p.lost;
            if a.read_at.is_none() && self.parser.start_read(a.has_slice) {
                a.read_at = Some(p.start);
            }
        }
    }

    fn close(&mut self, a: &OpenAu, end: u64, out: &mut Vec<AuBoundary>) {
        out.push(AuBoundary {
            start: a.start,
            end,
            meta: self.parser.take(),
            start_read: a.read_at.is_some(),
            read_at: a.read_at.unwrap_or(end),
        });
    }
}

impl<P: NalParser> AuFramer for Framer<P> {
    fn push(&mut self, data: &[u8], out: &mut Vec<AuBoundary>) {
        let mut rest = data;
        while !rest.is_empty() {
            // Recherche vectorisée : une boucle octet par octet, la plus chaude de l'indexation
            // vidéo, voyait son débit dépendre de son placement dans le binaire (erratum JCC).
            let Some(k) = memchr::memchr(1, rest) else {
                self.consume(rest);
                self.offset += rest.len() as u64;
                return;
            };
            self.consume(&rest[..k]);
            let one_at = self.offset + k as u64;
            if self.zeros >= 2 {
                // `00 00 01`, précédé d'un `zero_byte` s'il existe (code de 4 octets, sauf en
                // MPEG-2).
                let back = if self.zeros >= 3 && self.parser.four_byte_codes() {
                    3
                } else {
                    2
                };
                let zeros = self.zeros;
                self.end_nal(true, out);
                self.buf.clear();
                self.pending = Some(Pending {
                    start: one_at.saturating_sub(back),
                    unit_at: one_at + 1,
                    len: 0,
                    cap: 0,
                    at_pes: self
                        .pes_at
                        .is_some_and(|at| at + 2 <= one_at && at + zeros >= one_at),
                    lost: false,
                });
                self.zeros = 0;
            } else {
                self.consume(&rest[k..=k]);
            }
            self.offset = one_at + 1;
            rest = &rest[k + 1..];
        }
    }

    fn lose(&mut self) {
        // Avant le 1er code de début, aucune AU n'est ouverte.
        if let Some(p) = &mut self.pending {
            p.lost = true;
        }
    }

    fn pes_start(&mut self) {
        self.pes_at = Some(self.offset);
    }

    /// Termine le flux : l'AU ouverte n'est rendue que si elle a une tranche, ou est entamée. Des jeux de
    /// paramètres, AUD ou SEI seuls (flux fait seulement de SPS/PPS, ou fin de flux après la
    /// dernière image) ne font pas une image : leurs octets ne sont dans aucune AU.
    fn finish(&mut self, out: &mut Vec<AuBoundary>) {
        self.end_nal(false, out);
        self.buf.clear();
        self.zeros = 0;
        if let Some(a) = self.au.take().filter(|a| a.has_slice || a.lost) {
            self.close(&a, self.offset, out);
        }
        self.parser.end();
    }

    fn events(&mut self, out: &mut Vec<EsEvent>) {
        self.parser.events(out);
    }

    fn dropped_events(&self) -> u64 {
        self.parser.dropped()
    }

    fn access_from(&mut self, at: u64) {
        self.parser.access_from(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MAX_HEADER_BYTES, MAX_PARAM_SET_BYTES, MAX_SLICE_HEADER_BYTES, h264::H264};

    #[test]
    fn header_buffer_is_bounded() {
        let big = vec![0xFF_u8; 10 << 20];
        for (header, bound) in [
            (0x06, MAX_HEADER_BYTES),
            (0x67, MAX_PARAM_SET_BYTES),
            (0x65, MAX_SLICE_HEADER_BYTES),
        ] {
            let mut f = Framer::new(H264::default());
            let mut out = Vec::new();
            f.push(&[0, 0, 0, 1, header], &mut out);
            for c in big.chunks(1 << 16) {
                f.push(c, &mut out);
                assert!(f.buffered().1 <= MAX_PARAM_SET_BYTES);
            }
            let (len, cap) = f.buffered();
            assert_eq!(len, bound, "NAL {header:#x}");
            assert!(cap <= MAX_PARAM_SET_BYTES, "capacité {cap}");
            assert_eq!(out, Vec::new());
        }
        assert_eq!(
            (
                MAX_HEADER_BYTES,
                MAX_PARAM_SET_BYTES,
                MAX_SLICE_HEADER_BYTES
            ),
            (4096, 65_536, 1024)
        );
    }

    /// Geste d'un essai : des octets, une perte, un début de PES.
    enum Do<'a> {
        Push(&'a [u8]),
        Lose,
        Pes,
    }
    use Do::{Lose, Pes, Push};

    /// (début, fin, début lu) de chaque AU.
    fn cuts<P: NalParser>(parser: P, steps: &[Do<'_>]) -> Vec<(u64, u64, bool)> {
        let mut f = Framer::new(parser);
        let mut out = Vec::new();
        for s in steps {
            match s {
                Push(b) => f.push(b, &mut out),
                Lose => f.lose(),
                Pes => f.pes_start(),
            }
        }
        f.finish(&mut out);
        out.iter().map(|a| (a.start, a.end, a.start_read)).collect()
    }

    const AUD: [u8; 6] = [0, 0, 0, 1, 9, 0xF0];
    const SPS: [u8; 7] = [0, 0, 0, 1, 0x67, 66, 0x80];
    const IDR: [u8; 8] = [0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21];
    /// Suite d'une tranche dont le début est perdu.
    const REST: [u8; 5] = [0x55; 5];

    #[ma_trace::covers("LOST.PIC.01")]
    #[test]
    fn lost_slice_start_closes_at_the_delimiter() {
        let steps = |loss| {
            [
                Push(&AUD),
                if loss { Lose } else { Pes },
                Push(&REST),
                Push(&AUD),
                Push(&IDR),
            ]
        };
        assert_eq!(
            cuts(H264::default(), &steps(true)),
            [(0, 11, false), (11, 25, true)]
        );
        // Sans perte, une AU sans tranche ne se ferme pas.
        assert_eq!(cuts(H264::default(), &steps(false)), [(0, 25, true)]);
        // Dernière image du flux.
        assert_eq!(
            cuts(H264::default(), &[Push(&AUD), Lose, Push(&REST)]),
            [(0, 11, false)]
        );
        assert_eq!(cuts(H264::default(), &[Push(&AUD), Push(&REST)]), []);
    }

    #[ma_trace::covers("LOST.PIC.01")]
    #[test]
    fn lost_slice_start_closes_at_a_pes_only() {
        let run = |second: &[Do<'_>]| {
            let mut steps = vec![Push(&SPS[..]), Lose, Push(&REST[..])];
            steps.extend(second.iter().map(|d| match d {
                Push(b) => Push(b),
                Lose => Lose,
                Pes => Pes,
            }));
            cuts(H264::default(), &steps)
        };
        // SPS ou tranche au 1er octet d'un PES : image suivante.
        assert_eq!(
            run(&[Pes, Push(&SPS), Push(&IDR)]),
            [(0, 12, false), (12, 27, true)]
        );
        assert_eq!(run(&[Pes, Push(&IDR)]), [(0, 12, false), (12, 20, true)]);
        // Zéros devant le code de début.
        assert_eq!(
            run(&[Pes, Push(&[0, 0]), Push(&IDR)]),
            [(0, 14, false), (14, 22, true)]
        );
        // Au milieu du PES : ils sont à l'image entamée.
        assert_eq!(run(&[Push(&SPS), Push(&IDR)]), [(0, 27, true)]);
        assert_eq!(
            run(&[Pes, Push(&REST), Push(&SPS), Push(&IDR)]),
            [(0, 32, true)]
        );
        // Le PES commence dans le code de début : l'unité a commencé avant lui.
        assert_eq!(
            run(&[Push(&IDR[..3]), Pes, Push(&IDR[3..])]),
            [(0, 20, true)]
        );
    }

    /// Une image ouverte par son délimiteur a le sien : seul un autre délimiteur la ferme, même si un
    /// PES (au PTS d'une image suivante) commence sur sa tranche.
    #[ma_trace::covers("LOST.PIC.01")]
    #[test]
    fn a_delimited_picture_closes_at_a_delimiter_only() {
        for head in [&SPS[..], &[]] {
            let end = 6 + head.len() as u64 + 5 + 8;
            assert_eq!(
                cuts(
                    H264::default(),
                    &[
                        Push(&AUD),
                        Push(head),
                        Lose,
                        Push(&REST),
                        Pes,
                        Push(&IDR),
                        Push(&AUD),
                        Push(&IDR),
                    ]
                ),
                [(0, end, true), (end, end + 14, true)]
            );
        }
    }

    #[ma_trace::covers("LOST.PIC.01")]
    #[test]
    fn mpeg2_start_is_the_picture_header() {
        use crate::mpeg2::Mpeg2;
        const SEQ: [u8; 12] = [0, 0, 1, 0xB3, 0x2D, 2, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
        const PIC: [u8; 8] = [0, 0, 1, 0, 0, 0x0F, 0xFF, 0xF8];
        const SLICE: [u8; 6] = [0, 0, 1, 1, 0x2B, 0x7E];
        // En-tête d'image perdu, tranches lues.
        assert_eq!(
            cuts(
                Mpeg2::default(),
                &[Push(&SEQ), Lose, Push(&SLICE), Push(&PIC), Push(&SLICE)]
            ),
            [(0, 18, false), (18, 32, true)]
        );
        // En-tête lu, toutes les tranches perdues : close au PES suivant, son début est lu.
        assert_eq!(
            cuts(
                Mpeg2::default(),
                &[Push(&PIC), Lose, Pes, Push(&PIC), Push(&SLICE)]
            ),
            [(0, 8, true), (8, 22, true)]
        );
    }

    #[test]
    fn a_loss_marks_the_picture_it_is_in() {
        // Perte après une image entière : la suivante, sans tranche encore, n'est pas entamée.
        let steps = [
            Push(&AUD[..]),
            Push(&IDR),
            Lose,
            Push(&AUD),
            Push(&SPS),
            Push(&AUD),
            Push(&IDR),
        ];
        assert_eq!(
            cuts(H264::default(), &steps),
            [(0, 14, true), (14, 41, true)]
        );
        // Avant le 1er code de début : sans effet.
        assert_eq!(
            cuts(H264::default(), &[Lose, Push(&AUD), Push(&IDR)]),
            [(0, 14, true)]
        );
    }
}
