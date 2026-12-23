//! Événements déclarés dans le manifeste (spec M8 décision 7, §3.4, `SEG.EVENT.02`) :
//! `EXT-X-DATERANGE` (dont `SCTE35-OUT`/`IN`/`CMD`) et `EXT-X-CUE-OUT`, `EXT-X-CUE-OUT-CONT`,
//! `EXT-X-CUE-IN` de la playlist d'une variante ouverte. Leur source est la ligne de la balise ;
//! ils rejoignent la table des événements de la base (`Store::put_events`), avec ceux que
//! relève l'indexation dans les segments (ID3, SCTE-35).
//!
//! - **Segment** : celui qui suit la balise (`DateRange::segment`, `Cue::segment`), ramené au
//!   rang de la table des segments (les segments reconstitués avant les listés le décalent). Une
//!   balise après le dernier segment n'a pas de segment. Exception, l'`EXT-X-DATERANGE` datée
//!   (ci-dessous) : le segment où tombe son instant.
//! - **Instant** (`time_s`, secondes dans la variante) : début déclaré de son segment (somme des
//!   `EXTINF` des listés qui le précèdent). Pour un `EXT-X-DATERANGE` dont le `START-DATE` et un
//!   `EXT-X-PROGRAM-DATE-TIME` en vigueur sur le segment de la balise (posé sur lui ou sur un
//!   listé antérieur, prolongé par les `EXTINF` ; le dernier segment pour une balise en fin de
//!   playlist) se lisent : début de ce segment + `START-DATE` − sa date, et son segment est
//!   celui de la table dont la durée déclarée contient cet instant (balises toutes en tête d'une
//!   VOD, insertion publicitaire). Instant hors de la playlist : gardé, sans segment, « non
//!   placé ». Sans segment ni instant : « non placé » (`placed = false`), gardé dans la liste.
//!   Le contrôle de cohérence se sert des mêmes segments.
//! - **Bornes** : au plus [`MAX_MANIFEST_EVENTS`] balises relevées par playlist (au-delà, un
//!   message), borne appliquée avant toute copie ; le modèle lui-même garde au plus
//!   `ma_hls::MAX_SEGMENTS_PER_PLAYLIST` balises de chaque genre (`hls-too-many-entries`) ;
//!   charge SCTE-35 coupée à `MAX_EVENT_PAYLOAD` octets à la copie ; textes bornés par la base
//!   (`ma_store::MAX_EVENT_TEXT`).

use std::collections::BTreeSet;

use ma_core::{Family, Message, Param, Severity};
use ma_hls::{Cue, CueKind, DateRange, MediaPlaylist, date_seconds};
use ma_store::{EventKind, EventRow, EventSource, MAX_EVENT_PAYLOAD};

use super::table::SegmentOrigin;
use super::{SegmentTable, VariantRef};
use crate::messages::HLS_EVENTS_CAPPED;

/// Balises d'événements relevées au plus par playlist.
pub const MAX_MANIFEST_EVENTS: usize = 10_000;

/// Sous-famille (famille `Hls`) des messages d'événements et de cohérence.
pub const EVENTS_SUB_FAMILY: &str = "Events";

/// Nom de la playlist d'une variante ou d'un rendu dans les messages (`playlist`).
pub(crate) fn playlist_name(which: VariantRef) -> String {
    match which {
        VariantRef::Variant(n) => format!("variant:{n}"),
        VariantRef::Rendition(n) => format!("rendition:{n}"),
    }
}

/// Segments reconstitués avant le 1er listé dans `table` : décalage des rangs de la playlist.
pub(crate) fn listed_base(table: &SegmentTable) -> u32 {
    (0..table.len())
        .find(|&i| matches!(table.fixed(i).origin, SegmentOrigin::Listed { .. }))
        .unwrap_or(0)
}

/// Rang dans la table du segment `rank` de la playlist (`None` : après le dernier).
fn table_index(media: &MediaPlaylist, base: u32, rank: u32) -> Option<u32> {
    ((rank as usize) < media.segments.len()).then(|| base.saturating_add(rank))
}

/// Segments de la table qui portent une balise d'événement du manifeste (`any`, segment placé
/// comme pour [`manifest_events`]), et ceux qui portent une coupure (`EXT-X-CUE-OUT`, `SCTE35-OUT`) avec la ligne de sa 1re balise.
pub(crate) struct DeclaredTags {
    pub(crate) any: BTreeSet<u32>,
    pub(crate) outs: Vec<(u32, u32)>,
}

pub(crate) fn declared_tags(media: &MediaPlaylist, table: &SegmentTable) -> DeclaredTags {
    let placer = Placer::new(media, table);
    let mut any = BTreeSet::new();
    let mut outs = Vec::new();
    for d in &media.dateranges {
        if let Some(k) = placer.daterange(d).segment {
            any.insert(k);
            if d.scte35_out.is_some() {
                outs.push((k, d.line));
            }
        }
    }
    for c in &media.cues {
        if let Some(k) = placer.rank(c.segment).segment {
            any.insert(k);
            if matches!(c.kind, CueKind::Out { .. }) {
                outs.push((k, c.line));
            }
        }
    }
    outs.sort_unstable();
    outs.dedup_by_key(|o| o.0);
    DeclaredTags { any, outs }
}

/// Place d'une balise : segment de la table, instant (secondes dans la variante), placée.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Place {
    pub(crate) segment: Option<u32>,
    pub(crate) time_s: Option<f64>,
    pub(crate) placed: bool,
}

/// Placement des balises d'une playlist dans la table de ses segments.
pub(crate) struct Placer<'a> {
    media: &'a MediaPlaylist,
    table: &'a SegmentTable,
    base: u32,
    dates: Vec<Option<f64>>,
    /// Segments listés de la table : (début déclaré, fin déclarée, rang), triés par début.
    spans: Vec<(f64, f64, u32)>,
}

impl<'a> Placer<'a> {
    pub(crate) fn new(media: &'a MediaPlaylist, table: &'a SegmentTable) -> Self {
        let base = listed_base(table);
        let spans = (0..media.segments.len())
            .filter_map(|i| {
                let k = base.saturating_add(u32::try_from(i).ok()?);
                let f = (k < table.len()).then(|| table.fixed(k))?;
                let start = f.declared_start?;
                Some((start, start + f.declared_duration?, k))
            })
            .collect();
        Placer {
            media,
            table,
            base,
            dates: segment_dates(media),
            spans,
        }
    }

    /// Début déclaré du segment de la table `k`.
    fn start(&self, k: u32) -> Option<f64> {
        (k < self.table.len())
            .then(|| self.table.fixed(k).declared_start)
            .flatten()
    }

    /// Balise qui précède le segment `rank` de la playlist : ce segment, à son début.
    pub(crate) fn rank(&self, rank: u32) -> Place {
        let segment = table_index(self.media, self.base, rank);
        let time_s = segment.and_then(|k| self.start(k));
        Place {
            segment,
            time_s,
            placed: time_s.is_some(),
        }
    }

    /// `EXT-X-DATERANGE` : avec son `START-DATE` et une date de programme en vigueur (sur le
    /// segment de la balise, ou sur le dernier pour une balise en fin de playlist), le segment
    /// où tombe cet instant ; hors de la playlist, instant gardé, sans segment, non placée.
    /// Sinon, le segment qui suit la balise.
    pub(crate) fn daterange(&self, d: &DateRange) -> Place {
        let n = self.media.segments.len();
        let dated = (n > 0)
            .then(|| {
                let r = (d.segment as usize).min(n - 1);
                let sd = date_seconds(&d.start_date)?;
                let pdt = self.dates.get(r).copied().flatten()?;
                let k = self.base.saturating_add(u32::try_from(r).ok()?);
                Some(self.start(k)? + (sd - pdt))
            })
            .flatten();
        let Some(t) = dated else {
            return self.rank(d.segment);
        };
        let i = self.spans.partition_point(|s| s.1 <= t);
        let segment = self
            .spans
            .get(i)
            .filter(|s| s.0 <= t && t < s.1)
            .map(|s| s.2);
        Place {
            segment,
            time_s: Some(t),
            placed: segment.is_some(),
        }
    }
}

/// Date (`EXT-X-PROGRAM-DATE-TIME`, secondes Unix) en vigueur au début de chaque segment listé :
/// celle posée sur lui, sinon celle du dernier listé qui en a une, prolongée par les `EXTINF`.
fn segment_dates(media: &MediaPlaylist) -> Vec<Option<f64>> {
    let mut at: Option<f64> = None;
    media
        .segments
        .iter()
        .map(|s| {
            if let Some(d) = s.program_date_time.as_deref().and_then(date_seconds) {
                at = Some(d);
            }
            let here = at;
            at = at.map(|d| d + s.duration);
            here
        })
        .collect()
}

/// Balise d'événement de la playlist, empruntée (aucune copie avant la borne).
#[derive(Clone, Copy)]
enum Tag<'a> {
    Date(&'a DateRange),
    Cue(&'a Cue),
}

impl Tag<'_> {
    fn line(self) -> u32 {
        match self {
            Tag::Date(d) => d.line,
            Tag::Cue(c) => c.line,
        }
    }
}

/// Balises de `media` dans l'ordre des lignes (les deux listes du modèle le sont déjà).
fn tags_in_order(media: &MediaPlaylist) -> impl Iterator<Item = Tag<'_>> {
    let mut dates = media.dateranges.iter().peekable();
    let mut cues = media.cues.iter().peekable();
    std::iter::from_fn(move || match (dates.peek(), cues.peek()) {
        (Some(d), Some(c)) if c.line < d.line => cues.next().map(Tag::Cue),
        (Some(_), _) => dates.next().map(Tag::Date),
        (None, _) => cues.next().map(Tag::Cue),
    })
}

/// Événements de la playlist `media` d'une variante dont la table est `table`, et le message
/// de borne s'il y a lieu (voir le module). La borne est appliquée avant toute copie : seules les
/// [`MAX_MANIFEST_EVENTS`] premières balises (dans l'ordre des lignes) deviennent des lignes, et
/// leur charge SCTE-35 est coupée à [`MAX_EVENT_PAYLOAD`] octets à la copie (taille d'origine
/// gardée).
pub(crate) fn manifest_events(
    media: &MediaPlaylist,
    table: &SegmentTable,
    which: VariantRef,
) -> (Vec<EventRow>, Vec<Message>) {
    let placer = Placer::new(media, table);
    let mut tags = tags_in_order(media);
    let kept: Vec<Tag<'_>> = tags.by_ref().take(MAX_MANIFEST_EVENTS).collect();
    let mut msgs = Vec::new();
    if let Some(first_dropped) = tags.next() {
        msgs.push(
            Message::new(
                &HLS_EVENTS_CAPPED,
                Severity::Warning,
                Family::Hls,
                EVENTS_SUB_FAMILY,
            )
            .param("max", Param::UInt(MAX_MANIFEST_EVENTS as u64))
            .at_manifest(&playlist_name(which), first_dropped.line()),
        );
    }
    let out = kept
        .into_iter()
        .map(|tag| match tag {
            Tag::Date(d) => {
                let Place {
                    segment,
                    time_s,
                    placed,
                } = placer.daterange(d);
                let start_date = date_seconds(&d.start_date);
                let duration_s = d.duration.or(d.planned_duration).or_else(|| {
                    let end = date_seconds(d.end_date.as_deref()?)?;
                    Some(end - start_date?).filter(|x| *x >= 0.0)
                });
                let (value, bytes) = [
                    ("SCTE35-OUT", &d.scte35_out),
                    ("SCTE35-IN", &d.scte35_in),
                    ("SCTE35-CMD", &d.scte35_cmd),
                ]
                .into_iter()
                .find_map(|(name, bytes)| Some((Some(name.to_string()), bytes.as_deref()?)))
                .unwrap_or((None, &[]));
                EventRow {
                    seq: 0,
                    kind: EventKind::HlsDateRange,
                    source: EventSource::ManifestLine { line: d.line },
                    segment,
                    pts: None,
                    time_s,
                    duration_s,
                    scheme: d.class.clone(),
                    value,
                    id: (!d.id.is_empty()).then(|| d.id.clone()),
                    payload: bytes[..bytes.len().min(MAX_EVENT_PAYLOAD)].to_vec(),
                    payload_len: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
                    placed,
                    timescale: None,
                    unit: None,
                }
            }
            Tag::Cue(c) => {
                let Place {
                    segment,
                    time_s,
                    placed,
                } = placer.rank(c.segment);
                let (value, duration_s) = match c.kind {
                    CueKind::Out { duration } => ("CUE-OUT", duration),
                    CueKind::OutCont => ("CUE-OUT-CONT", None),
                    CueKind::In => ("CUE-IN", None),
                };
                EventRow {
                    seq: 0,
                    kind: EventKind::HlsCue,
                    source: EventSource::ManifestLine { line: c.line },
                    segment,
                    pts: None,
                    time_s,
                    duration_s,
                    scheme: None,
                    value: Some(value.to_string()),
                    id: None,
                    payload: Vec::new(),
                    payload_len: 0,
                    placed,
                    timescale: None,
                    unit: None,
                }
            }
        })
        .collect();
    (out, msgs)
}
