//! Cohérence des métadonnées HDR (sous-famille `hdr`), H.264 et HEVC : entre elles, avec la VUI, et
//! avec ce que déclare le conteneur. Aucune de ces règles n'est une obligation de H.264 ou de H.265.
//!
//! Une valeur que la norme définit comme « non indiquée » (niveau de lumière 0, luminance de mastering
//! hors plage) ne se compare à rien.

use ma_core::Codec;
use ma_core::facts::{FactId, FactSource, FactUnit, HdrNature, VideoFacts};
use ma_core::hdr::{DoviConfig, Mastering};

use crate::log::{Detail, Sink, text, uint};
use crate::output::Entry;
use crate::{Declared, TrackContext, Why, Wrapping, rule};

const PQ: u8 = 16;
const HLG: u8 = 18;
/// `colour_primaries` de BT.2020 et de BT.2100.
const BT2020: u8 = 9;

/// Luminance de mastering, par pas de 0,0001 cd/m², en cd/m².
fn nits(v: u32) -> String {
    let (whole, part) = (v / 10_000, v % 10_000);
    if part == 0 {
        return whole.to_string();
    }
    format!("{whole}.{part:04}")
        .trim_end_matches('0')
        .to_owned()
}

pub(crate) struct Hdr {
    /// Où le conteneur déclare Dolby Vision ; `None` : il ne le peut pas, ou on ne l'a pas lu.
    declares: Option<&'static str>,
    /// La PMT a changé pendant la séquence.
    changed: bool,
    track: Option<DoviConfig>,
    dovi: Option<DoviConfig>,
    sequence: u32,
    first: u32,
    /// Images de la séquence lues intactes, sans RPU jusqu'ici.
    without_rpu: u64,
    rpu: bool,
}

impl Hdr {
    pub fn new(ctx: &TrackContext<'_>) -> Hdr {
        Hdr {
            declares: match ctx.wrapping {
                Wrapping::Ts => ctx.descriptors.map(|_| "ts"),
                Wrapping::Other => Some("mp4"),
                Wrapping::Raw => None,
            },
            changed: false,
            track: ctx.dovi,
            dovi: ctx.dovi,
            sequence: 0,
            first: 0,
            without_rpu: 0,
            rpu: false,
        }
    }

    /// PMT des séquences suivantes (TS) ; sa configuration Dolby Vision est dans leurs faits.
    pub fn declare(&mut self, d: Declared) {
        self.declares = matches!(d, Declared::One(_)).then_some("ts");
        self.track = None;
        self.changed = d.changed();
    }

    /// Juge les faits d'une séquence, dont l'image `sink.idx` est la première.
    pub fn open(&mut self, f: &VideoFacts, sink: &mut Sink<'_>) {
        self.sequence = sink.log.sequence();
        self.first = sink.idx;
        self.dovi = f.dynamic_hdr.dovi.or(self.track);
        self.without_rpu = 0;
        self.rpu = false;
        if f.codec() == Codec::Mpeg2 {
            return;
        }
        if self.changed {
            let rule = &rule::HDR_DOVI_SIGNALLING;
            sink.log.not_judged(self.sequence, rule, Why::PmtChanged);
        }
        light(f, sink);
        self.colour(f, sink);
    }

    fn colour(&self, f: &VideoFacts, sink: &mut Sink<'_>) {
        // Le transfert préféré de la SEI 147 l'emporte sur celui de la VUI (H.265 §D.3.38).
        let transfer = f.alternative_transfer.or(f.transfer);
        let name = match transfer {
            Some(PQ) => Some("PQ"),
            Some(HLG) => Some("HLG"),
            _ => None,
        };
        // Une couche de base Dolby Vision compatible avec aucune norme n'est pas du BT.2020.
        // Sans configuration, cette compatibilité n'est pas connue.
        let proprietary = self
            .dovi
            .map_or(f.dynamic_hdr.dolby_vision, |d| d.compatibility == 0);
        if let Some(name) = name.filter(|_| f.primaries != Some(BT2020) && !proprietary) {
            sink.put(&rule::HDR_PRIMARIES, "", false, || Detail {
                fact: Some(FactId::Primaries),
                field: f.source(FactId::Primaries),
                values: vec![
                    text(name),
                    text(
                        f.primaries
                            .map_or_else(|| "none".to_owned(), |p| p.to_string()),
                    ),
                    text("BT.2100"),
                ],
            });
        }
        if f.dynamic_hdr.hdr10plus && transfer != Some(PQ) && f.transfer != Some(PQ) {
            sink.put(&rule::HDR_10PLUS_WITHOUT_PQ, "", false, || Detail {
                fact: Some(FactId::DynamicHdr),
                field: f.source(FactId::Transfer),
                values: vec![
                    text(transfer.map_or_else(|| "none".to_owned(), |t| t.to_string())),
                    text("SMPTE ST 2094-40"),
                ],
            });
        }
        if f.hdr == Some(HdrNature::Pq) {
            let reason = if f.content_light.is_some() || f.mastering.is_some() {
                "zero"
            } else {
                "absent"
            };
            sink.put(&rule::HDR_PQ_WITHOUT_METADATA, "", false, || Detail {
                fact: Some(FactId::HdrNature),
                field: f.source(FactId::Transfer),
                values: vec![
                    text(reason),
                    // La clause de la TS 101 154 ne porte que sur HEVC ; en H.264, aucune SEI
                    // n'est nécessaire au décodage.
                    text(if f.codec() == Codec::H264 {
                        "H.264 §7.4.2.3"
                    } else {
                        "ETSI TS 101 154 §5.14.4.4.3"
                    }),
                ],
            });
        }
    }

    pub fn entry(&mut self, codec: Codec, e: &Entry, sink: &mut Sink<'_>) {
        if e.dolby
            && self.dovi.is_none()
            && let Some(container) = self.declares
        {
            sink.put(&rule::HDR_DOVI_SIGNALLING, "unsignalled", false, || {
                Detail {
                    fact: Some(FactId::DynamicHdr),
                    field: None,
                    values: vec![
                        text("unsignalled"),
                        uint(rpu_nal(codec)),
                        text(container),
                        text("none"),
                    ],
                }
            });
        }
        // Une unité perdue a pu être celle-là.
        self.rpu |= e.rpu;
        if codec != Codec::Mpeg2 && !sink.quiet && !e.broken && !e.pictures.is_empty() {
            self.without_rpu += 1;
        }
    }

    /// Une entrée n'a pas été lue en entier : l'absence de RPU n'est plus sûre.
    pub fn entry_cut(&mut self) {
        self.rpu = true;
    }

    /// Fin de la séquence.
    pub fn close(&mut self, codec: Codec, sink: &mut Sink<'_>) {
        let images = std::mem::take(&mut self.without_rpu);
        let Some(d) = self.dovi.filter(|d| d.rpu) else {
            return;
        };
        if self.rpu || images == 0 {
            return;
        }
        let at = (self.sequence, self.first);
        sink.raise(at, &rule::HDR_DOVI_SIGNALLING, "no_rpu", false, || Detail {
            fact: Some(FactId::DynamicHdr),
            field: Some(FactSource {
                unit: FactUnit::Container,
                field: "dv_profile",
            }),
            values: vec![
                text("no_rpu"),
                uint(rpu_nal(codec)),
                text(self.declares.unwrap_or("none")),
                text(d.profile.to_string()),
            ],
        });
    }
}

/// Niveaux de lumière du contenu et luminance de l'écran de mastering.
fn light(f: &VideoFacts, sink: &mut Sink<'_>) {
    let Some(c) = f.content_light else {
        return;
    };
    let field = f.source(FactId::ContentLight);
    if c.max_cll != 0 && c.max_fall > c.max_cll {
        sink.put(&rule::HDR_FALL_OVER_CLL, "", false, || Detail {
            fact: Some(FactId::ContentLight),
            field,
            values: vec![
                uint(c.max_fall),
                uint(c.max_cll),
                text(light_clause(f.codec())),
            ],
        });
    }
    let max = f.mastering.and_then(Mastering::known_max_luminance);
    if let Some(max) = max.filter(|l| u32::from(c.max_cll) * 10_000 > *l) {
        sink.put(&rule::HDR_CLL_OVER_MASTERING, "", false, || Detail {
            fact: Some(FactId::ContentLight),
            field,
            values: vec![
                uint(c.max_cll),
                text(nits(max)),
                text(light_clause(f.codec())),
            ],
        });
    }
}

/// Type de NAL des métadonnées dynamiques Dolby Vision.
fn rpu_nal(codec: Codec) -> u8 {
    if codec == Codec::H264 { 28 } else { 62 }
}

fn light_clause(codec: Codec) -> &'static str {
    if codec == Codec::H264 {
        "H.264 §D.2.31"
    } else {
        "H.265 §D.3.35"
    }
}
