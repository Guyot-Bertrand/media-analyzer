//! Relevé des événements portés par un TS (spec M8 §3.4, `SEG.EVENT.01`) : PES ID3 (métadonnées
//! temporisées HLS) et sections SCTE-35.
//!
//! **Pas de second assemblage** : ces flux sont déjà des pistes de M8-0 (`TrackKind::Data` à
//! unités PES pour l'ID3, `TrackKind::Scte35` à unités `Section`), découpées par
//! [`crate::tracks`]. Le relevé ([`EventTap`]) est appelé à l'émission de chaque unité de ces
//! pistes ; il garde sa position (paquet de début), sa piste, son segment de piste, son instant
//! dans le repère de la piste (affichage seulement) et sa charge utile déjà découpée, coupée à
//! [`ma_store::MAX_EVENT_PAYLOAD`] octets (taille d'origine notée). Le relevé ne relit pas la
//! PMT : la piste ID3 est reconnue par la structure (`EsInfo::id3`).
//!
//! - **Aucun décodage SCTE-35** (M10) : la section est gardée telle quelle (en-tête et corps).
//! - **ID3** : seuls l'en-tête `ID3v2` et les identifiants de ses premières trames sont lus
//!   ([`id3_frames`]), lecture bornée qui ne panique sur aucune entrée.
//! - **Placement** : jamais ici. Sur les images, par l'alignement de M8-0 puis
//!   `Store::events_at` ; dans les segments HLS, par la position, à la lecture.
//! - **Borne** : au plus [`MAX_TS_EVENTS`] événements par fichier ; au-delà, les suivants sont
//!   ignorés et un message `ts-events-capped` est émis une fois.

use ma_core::{Family, Message, MessageSink, Param, Severity, Unit};
use ma_store::{
    EVENT_BATCH_BYTES, EventKind, EventRow, EventSource, MAX_BATCH_ROWS, MAX_EVENT_TEXT,
};

use crate::messages::EVENTS_CAPPED;
use crate::tracks::ts_pid;

/// Schéma d'un événement ID3 (celui de l'`emsg` ID3 de CMAF, pour une liste commune avec M8b).
pub const ID3_SCHEME: &str = "https://aomedia.org/emsg/ID3";
/// Schéma d'une section SCTE-35 binaire (celui de l'`emsg` SCTE-35 et de DASH).
pub const SCTE35_SCHEME: &str = "urn:scte:scte35:2013:bin";
/// Événements relevés au plus par fichier (entrée hostile : un PES ID3 par paquet).
pub const MAX_TS_EVENTS: u64 = 100_000;
/// Trames ID3 dont l'identifiant est relevé, au plus.
const MAX_ID3_FRAMES: usize = 16;

const SUB_FAMILY: &str = "events";

/// Identifiants des premières trames d'une balise `ID3v2` en tête de `payload` (versions 2.2 à
/// 2.4), séparés par des espaces, au plus 16 trames et [`MAX_EVENT_TEXT`] octets ;
/// `None` si `payload` ne commence pas par un en-tête `ID3v2` lisible. Jamais de panique : toute
/// longueur est bornée par les octets présents.
#[must_use]
pub fn id3_frames(payload: &[u8]) -> Option<String> {
    let head = payload.get(..10)?;
    if &head[..3] != b"ID3"
        || head[3] < 2
        || head[3] > 4
        || head[6..10].iter().any(|b| b & 0x80 != 0)
    {
        return None;
    }
    let major = head[3];
    let synchsafe = |b: &[u8]| {
        b.iter()
            .fold(0usize, |n, &x| n << 7 | usize::from(x & 0x7F))
    };
    let size = synchsafe(&head[6..10]);
    let end = payload.len().min(10usize.saturating_add(size));
    let mut at = 10usize;
    // En-tête étendu (2.3, 2.4) : sauté.
    if major >= 3 && head[5] & 0x40 != 0 {
        let b = payload.get(at..at + 4)?;
        let n = if major == 4 {
            synchsafe(b)
        } else {
            b.iter()
                .fold(0usize, |n, &x| n << 8 | usize::from(x))
                .saturating_add(4)
        };
        at = at.saturating_add(n);
    }
    let (id_len, header) = if major == 2 { (3, 6) } else { (4, 10) };
    let mut ids: Vec<&str> = Vec::new();
    while ids.len() < MAX_ID3_FRAMES && at.saturating_add(header) <= end {
        let h = &payload[at..at + header];
        let id = &h[..id_len];
        // Bourrage (octets nuls) ou identifiant invalide : fin des trames.
        if !id
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            break;
        }
        let len = match major {
            2 => h[3..6].iter().fold(0usize, |n, &x| n << 8 | usize::from(x)),
            3 => h[4..8].iter().fold(0usize, |n, &x| n << 8 | usize::from(x)),
            _ => synchsafe(&h[4..8]),
        };
        ids.push(std::str::from_utf8(id).ok()?);
        at = at.saturating_add(header).saturating_add(len);
    }
    let mut out = String::new();
    for id in ids {
        if out.len() + id.len() + 1 > MAX_EVENT_TEXT {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(id);
    }
    Some(out)
}

/// Valeur (`EventRow::value`) d'une section SCTE-35 en syntaxe longue : charge non gardée (la
/// section brute n'est pas disponible), taille d'origine dans `payload_len`.
pub const LONG_SECTION: &str = "long-section";

/// Relevé des événements des pistes ID3 et SCTE-35 (voir le module).
#[derive(Debug, Default)]
pub(crate) struct EventTap {
    /// Événements relevés depuis le début du fichier.
    count: u64,
    /// Borne atteinte (message émis).
    capped: bool,
    /// Prêts à envoyer avec la prochaine publication des unités.
    ready: Vec<EventRow>,
    /// Octets de charge de `ready`.
    bytes: usize,
}

impl EventTap {
    /// Unité `unit` d'une piste d'événements de genre `kind`, de charge utile `payload` (coupée
    /// par l'extraction, de taille d'origine `unit.size`).
    pub(crate) fn record(
        &mut self,
        kind: EventKind,
        unit: &Unit,
        payload: Vec<u8>,
        sink: &mut dyn MessageSink,
    ) {
        if self.count >= MAX_TS_EVENTS {
            if !self.capped {
                self.capped = true;
                sink.push(
                    Message::new(
                        &EVENTS_CAPPED,
                        Severity::Warning,
                        Family::Transport,
                        SUB_FAMILY,
                    )
                    .param("max", Param::UInt(MAX_TS_EVENTS))
                    .at(unit.offset)
                    .pid(ts_pid(unit.pid)),
                );
            }
            return;
        }
        self.count += 1;
        let mut payload = payload;
        let (scheme, value) = match kind {
            EventKind::Id3 => (ID3_SCHEME, id3_frames(&payload)),
            // Syntaxe longue (`section_syntax_indicator` à 1, hors SCTE 35) : l'assembleur n'en
            // garde pas l'en-tête étendu ni le CRC, la charge n'est donc pas la section brute.
            // Ligne marquée, sans charge, plutôt que présentée comme une `splice_info_section`.
            _ if payload.get(1).is_some_and(|b| b & 0x80 != 0) => {
                payload.clear();
                (SCTE35_SCHEME, Some(LONG_SECTION.to_string()))
            }
            _ => (SCTE35_SCHEME, None),
        };
        self.bytes += payload.len();
        self.ready.push(EventRow {
            seq: 0,
            kind,
            source: EventSource::Bytes {
                offset: unit.offset,
                track: unit.pid,
                seg: unit.seg_hint,
            },
            segment: None,
            pts: unit.time,
            time_s: None,
            duration_s: None,
            scheme: Some(scheme.to_string()),
            value,
            id: None,
            payload,
            payload_len: unit.size,
            placed: unit.time.is_some(),
            timescale: None,
            unit: None,
        });
    }

    /// Un lot plein attend : [`MAX_BATCH_ROWS`] lignes ou [`EVENT_BATCH_BYTES`] octets de
    /// charge (la mémoire retenue entre deux envois reste de quelques Mio).
    pub(crate) fn full(&self) -> bool {
        self.ready.len() >= MAX_BATCH_ROWS || self.bytes >= EVENT_BATCH_BYTES
    }

    /// Événements prêts, à joindre au prochain envoi des unités.
    pub(crate) fn take(&mut self) -> Vec<EventRow> {
        self.bytes = 0;
        std::mem::take(&mut self.ready)
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, reason = "octets de 7 bits, masqués")]
mod tests {
    /// Le lot est plein dès [`EVENT_BATCH_BYTES`] octets de charge, bien avant
    /// [`MAX_BATCH_ROWS`] lignes ; `take` remet le compte à zéro.
    #[test]
    fn tap_is_full_on_payload_bytes() {
        use ma_core::{TimeKind, UnitKind, VecSink};
        use ma_store::MAX_EVENT_PAYLOAD;
        let unit = Unit {
            pid: 0x1F4,
            seq: 0,
            offset: 0,
            size: 4096,
            kind: UnitKind::Section,
            time_kind: TimeKind::None,
            pts33: None,
            raw_time: None,
            samples: None,
            duration: None,
            time: None,
            seg: None,
            seg_hint: 0,
            damaged: false,
        };
        let mut sink = VecSink::default();
        let mut tap = super::EventTap::default();
        let per = EVENT_BATCH_BYTES / MAX_EVENT_PAYLOAD;
        assert!(per < MAX_BATCH_ROWS);
        for _ in 0..per - 1 {
            tap.record(
                EventKind::Scte35Section,
                &unit,
                vec![0; MAX_EVENT_PAYLOAD],
                &mut sink,
            );
        }
        assert!(!tap.full());
        tap.record(
            EventKind::Scte35Section,
            &unit,
            vec![0; MAX_EVENT_PAYLOAD],
            &mut sink,
        );
        assert!(tap.full());
        assert_eq!(tap.take().len(), per);
        assert!(!tap.full());
    }

    /// Section SCTE-35 en syntaxe longue : marquée, sans charge ; syntaxe courte : brute.
    #[test]
    fn long_syntax_section_is_marked() {
        use ma_core::{TimeKind, UnitKind, VecSink};
        let unit = Unit {
            pid: 0x1F4,
            seq: 0,
            offset: 0,
            size: 20,
            kind: UnitKind::Section,
            time_kind: TimeKind::None,
            pts33: None,
            raw_time: None,
            samples: None,
            duration: None,
            time: None,
            seg: None,
            seg_hint: 0,
            damaged: false,
        };
        let mut sink = VecSink::default();
        let mut tap = super::EventTap::default();
        tap.record(
            EventKind::Scte35Section,
            &unit,
            vec![0xFC, 0xB0, 0x11, 1, 2],
            &mut sink,
        );
        tap.record(
            EventKind::Scte35Section,
            &unit,
            vec![0xFC, 0x30, 0x11, 1, 2],
            &mut sink,
        );
        let rows = tap.take();
        assert_eq!(rows[0].value.as_deref(), Some(super::LONG_SECTION));
        assert_eq!(rows[0].payload, Vec::<u8>::new());
        assert_eq!(rows[0].payload_len, 20);
        assert_eq!(rows[1].value, None);
        assert_eq!(rows[1].payload, [0xFC, 0x30, 0x11, 1, 2]);
    }

    use super::*;
    use proptest::prelude::*;

    fn synchsafe(n: usize) -> [u8; 4] {
        [
            (n >> 21 & 0x7F) as u8,
            (n >> 14 & 0x7F) as u8,
            (n >> 7 & 0x7F) as u8,
            (n & 0x7F) as u8,
        ]
    }

    /// Balise ID3v2.4 : trames `(id, contenu)`.
    fn tag(frames: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (id, data) in frames {
            body.extend_from_slice(*id);
            body.extend(synchsafe(data.len()));
            body.extend([0, 0]);
            body.extend_from_slice(data);
        }
        body.extend([0; 8]);
        let mut v = b"ID3\x04\x00\x00".to_vec();
        v.extend(synchsafe(body.len()));
        v.extend(body);
        v
    }

    #[test]
    fn id3_frame_ids_are_listed() {
        let t = tag(&[
            (
                b"PRIV",
                b"com.apple.streaming.transportStreamTimestamp\0\0\0\0\0\0\0\0\x01",
            ),
            (b"TXXX", b"\x03ad\0break"),
        ]);
        assert_eq!(id3_frames(&t).as_deref(), Some("PRIV TXXX"));
        // Pas une balise ID3.
        assert_eq!(id3_frames(b"ID4\x04\0\0\0\0\0\0"), None);
        assert_eq!(id3_frames(b"ID3"), None);
        // Taille plus grande que les octets présents : bornée par eux.
        let mut cut = t.clone();
        cut.truncate(20);
        assert_eq!(id3_frames(&cut).as_deref(), Some("PRIV"));
    }

    proptest! {
        /// Aucune entrée ne fait paniquer la lecture ID3, et le texte reste borné.
        #[test]
        fn id3_never_panics(tail in proptest::collection::vec(any::<u8>(), 0..600), v in 0u8..6, f in any::<u8>()) {
            let mut b = vec![b'I', b'D', b'3', v, 0, f];
            b.extend(tail);
            if let Some(s) = id3_frames(&b) {
                prop_assert!(s.len() <= MAX_EVENT_TEXT);
            }
        }
    }
}
