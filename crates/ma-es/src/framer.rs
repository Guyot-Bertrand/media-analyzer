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

use crate::events::EsEvent;
use crate::startcode::{trailing_dropped, zeros_after};
use crate::{AuBoundary, AuFramer, AuMeta, MAX_PARAM_SET_BYTES};

/// Rôle d'un NAL (ou d'un code de début MPEG-2) dans le découpage en AU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NalKind {
    /// N'ouvre jamais d'AU (bourrage, fin de séquence, SEI suffixe…).
    Other,
    /// Ouvre une AU s'il suit une tranche de l'AU courante (AUD, SPS, SEI préfixe…).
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
}

/// AU ouverte.
struct OpenAu {
    start: u64,
    has_slice: bool,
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
        let opens = matches!(kind, NalKind::Opener | NalKind::FirstSlice)
            && self.au.as_ref().is_none_or(|a| a.has_slice);
        if opens {
            if let Some(a) = self.au.take() {
                out.push(AuBoundary {
                    start: a.start,
                    end: p.start,
                    meta: self.parser.take(),
                });
            }
            self.au = Some(OpenAu {
                start: p.start,
                has_slice: false,
            });
        }
        if let Some(a) = &mut self.au {
            self.parser.add();
            a.has_slice |= matches!(kind, NalKind::FirstSlice | NalKind::Slice);
        }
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
                self.end_nal(true, out);
                self.buf.clear();
                self.pending = Some(Pending {
                    start: one_at.saturating_sub(back),
                    unit_at: one_at + 1,
                    len: 0,
                    cap: 0,
                });
                self.zeros = 0;
            } else {
                self.consume(&rest[k..=k]);
            }
            self.offset = one_at + 1;
            rest = &rest[k + 1..];
        }
    }

    /// Termine le flux : l'AU ouverte n'est rendue que si elle a une tranche. Des jeux de
    /// paramètres, AUD ou SEI seuls (flux fait seulement de SPS/PPS, ou fin de flux après la
    /// dernière image) ne font pas une image : leurs octets ne sont dans aucune AU.
    fn finish(&mut self, out: &mut Vec<AuBoundary>) {
        self.end_nal(false, out);
        self.buf.clear();
        self.zeros = 0;
        if let Some(a) = self.au.take().filter(|a| a.has_slice) {
            out.push(AuBoundary {
                start: a.start,
                end: self.offset,
                meta: self.parser.take(),
            });
        }
        self.parser.end();
    }

    fn events(&mut self, out: &mut Vec<EsEvent>) {
        self.parser.events(out);
    }

    fn dropped_events(&self) -> u64 {
        self.parser.dropped()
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
}
