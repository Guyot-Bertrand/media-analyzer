//! Pistes d'un MP4/MOV autres que les vidéos analysées (M8b Tâche 9, MP4.DEMUX.02) : nature,
//! unités tirées des tables, segment de piste et horizon.
//!
//! # Pistes
//!
//! Chaque piste non vidéo (et chaque vidéo d'un codec non lu) devient une ligne
//! `TrackRow { pid: track_ID, program: 0, stream_type: 0, kind, unit }` ([`classify`]) :
//!
//! - **audio** d'un codec reconnu par son entrée (`mp4a` AAC ⇒ `Aac`, `ac-3`, `ec-3`, `.mp3` ou
//!   `mp4a` d'`objectTypeIndication` 0x69/0x6B ⇒ `MpegAudio`) : unités `AudioFrame` (un
//!   échantillon = une trame) ; une autre piste `soun` : `Audio(None)`, unités `Pes` ;
//! - **sous-titres** (entrées `tx3g`, `wvtt`, `stpp`, `c608` ; handlers `subt`, `sbtl`, `clcp`) :
//!   `Subtitles`, unités `Pes` ;
//! - **vidéo** d'un codec non lu (`av01`, `vp09`…) : `VideoOther`, unités `Pes` ;
//! - **le reste** (métadonnées `meta`, événements `evte`, handler inconnu) : `Data`, unités `Pes`.
//!
//! # Unités
//!
//! Une unité par échantillon, en ordre de décodage, lue dans les tables ou les fragments seuls
//! (aucun octet du `mdat`) : `offset` et `size` de l'échantillon, `time_kind = Pts`, `pts33` toujours absent
//! (aucun instant n'est ramené à 33 bits, D2/F4), `raw_time` = instant brut dans le repère de la
//! piste (liste d'édition appliquée, signé : une amorce AAC reste négative), `time` = instant dans
//! l'horloge commune (`Timeline::common`), `seg` = période (0 pour un fichier),
//! durée (`Timeline::duration_common`) pour une trame audio seulement. Aucune unité n'est sans
//! instant : l'alignement par période (`PeriodPicker`, sans borne en position) n'a jamais
//! d'unité sans `time` à compter.
//!
//! Un échantillon qui dépasse la fin du fichier arrête la piste (`mp4-samples-beyond-file`,
//! comme une vidéo) ; une piste ainsi coupée, ou par la limite des tables, donne la fin de sa
//! dernière unité ([`Follower::cut_end`]) : l'alignement rend `Partial` les images d'après.
//!
//! # Segment et horizon
//!
//! Un segment de piste par période (`TrackSegment` ; en fMP4, chaque nouvelle période ouvre le
//! sien), ancré à sa 1re unité : `anchor` = son instant, `anchor_raw33 = 0`, sans objet hors TS ; `lo`/`hi` bornes des instants ;
//! `first_offset` = offset de la 1re unité ; `end_offset` ouvert, aucune époque PCR), renvoyé
//! quand il change. L'horizon (`TrackHorizon`) est le plus petit instant des échantillons lus
//! d'avance (fenêtre de [`super::media::AHEAD`] échantillons au plus, part d'un budget commun à
//! toutes les pistes non vidéo quand elles sont nombreuses ; comme l'ordre de présentation d'une
//! vidéo) ; il ne recule jamais ; fin de piste : `(période, i64::MAX, u64::MAX)`. Une piste
//! dont les instants reculent de plus que la fenêtre voit une unité arriver sous l'horizon déjà
//! publié (des réponses `Complete` données avant ne la comptaient pas) : c'est signalé une fois
//! par piste ([`Follower::went_back`], `mp4-track-order`). Les tables d'une piste audio ou de
//! sous-titres ne le font pas (décalage de composition nul).

use ma_bmff::{CodecConfig, SampleTables, Timeline, Track};
use ma_core::{
    AudioCodec, Samples, TimeKind, TrackHorizon, TrackKind, TrackSegment, Unit, UnitKind,
};
use ma_store::TrackRow;

use super::media::Ahead;

/// Entrées d'échantillon de sous-titres.
const SUBTITLE_FORMATS: [[u8; 4]; 4] = [*b"tx3g", *b"wvtt", *b"stpp", *b"c608"];
/// Handlers de sous-titres.
const SUBTITLE_HANDLERS: [[u8; 4]; 3] = [*b"subt", *b"sbtl", *b"clcp"];

/// Nature et unité d'une piste qui n'est pas une vidéo analysée (voir le module).
pub(crate) fn classify(track: &Track) -> (TrackKind, UnitKind) {
    let entry = track.entries.first();
    let audio = entry.and_then(|e| match e.config {
        CodecConfig::Aac { .. } => Some(AudioCodec::Aac),
        CodecConfig::Ac3 => Some(AudioCodec::Ac3),
        CodecConfig::Eac3 => Some(AudioCodec::Eac3),
        CodecConfig::MpegAudio => Some(AudioCodec::MpegAudio),
        _ => None,
    });
    if let Some(c) = audio {
        return (TrackKind::Audio(Some(c)), UnitKind::AudioFrame);
    }
    let format = entry.map(|e| e.original);
    let kind = if &track.handler == b"soun" {
        TrackKind::Audio(None)
    } else if format.is_some_and(|f| SUBTITLE_FORMATS.contains(&f))
        || SUBTITLE_HANDLERS.contains(&track.handler)
    {
        TrackKind::Subtitles
    } else if &track.handler == b"vide" {
        TrackKind::VideoOther
    } else {
        TrackKind::Data
    };
    (kind, UnitKind::Pes)
}

/// Piste non vidéo à indexer : piste, ligne, tables.
pub(crate) struct OtherPlan {
    pub(crate) track: Track,
    pub(crate) row: TrackRow,
    pub(crate) tables: SampleTables,
}

/// Piste d'événements (entrée `evte`) : ses échantillons sont lus pour leurs `emib`
/// (`super::events`) ; timescale de la piste, constats déjà émis (une fois chacun).
#[derive(Debug)]
pub(crate) struct EventTrack {
    pub(crate) timescale: u32,
    pub(crate) large: bool,
    pub(crate) invalid: bool,
    pub(crate) boxes: bool,
}

/// Unités d'une piste non vidéo, produites à la suite de la vidéo (voir le module).
#[allow(clippy::struct_excessive_bools)] // états indépendants d'une piste
pub(crate) struct Follower<'t> {
    pub(crate) row: TrackRow,
    /// Piste d'événements (entrée `evte`).
    pub(crate) events: Option<EventTrack>,
    timeline: Timeline,
    pub(crate) ahead: Ahead<'t>,
    /// Échantillons annoncés par les tables.
    pub(crate) announced: u64,
    /// Taille de la ressource.
    len: u64,
    next_seq: u64,
    seg: Option<TrackSegment>,
    seg_changed: bool,
    /// Segments de périodes closes pas encore rendus par [`Self::marks`].
    closed: Vec<TrackSegment>,
    horizon: Option<TrackHorizon>,
    /// Fin de piste constatée (message de coupe émis une fois).
    pub(crate) reported: bool,
    /// Période du dernier échantillon rendu (`seg` des unités, du segment et de l'horizon) : 0
    /// pour un fichier non fragmenté, celle de son fragment sinon.
    period: u32,
    /// Tables coupées par une limite (la piste s'arrête avant sa fin).
    truncated: bool,
    /// Fin de la dernière unité rendue.
    end: Option<i64>,
    /// 1er échantillon (rang à partir de 0) dont l'instant précède l'horizon déjà publié, et
    /// s'il a été signalé par l'appelant (`mp4-track-order`, une fois par piste).
    pub(crate) went_back: Option<(u64, bool)>,
    /// Absente d'un nouvel init (variante fMP4) : ses `traf` ne sont plus indexés.
    pub(crate) detached: bool,
}

impl<'t> Follower<'t> {
    /// Piste `plan`, anticipation de `ahead` échantillons au plus.
    pub(crate) fn new(
        plan: &'t OtherPlan,
        movie_timescale: u32,
        len: u64,
        ahead: usize,
    ) -> Follower<'t> {
        Follower {
            row: plan.row.clone(),
            events: plan
                .track
                .entries
                .first()
                .is_some_and(|e| matches!(e.config, CodecConfig::Event))
                .then_some(EventTrack {
                    timescale: plan.track.timescale,
                    large: false,
                    invalid: false,
                    boxes: false,
                }),
            timeline: Timeline::of(&plan.track, movie_timescale),
            ahead: Ahead::new(&plan.tables).with_cap(ahead),
            announced: plan.tables.announced,
            len,
            next_seq: 0,
            seg: None,
            seg_changed: false,
            closed: Vec::new(),
            horizon: None,
            reported: false,
            period: 0,
            truncated: plan.tables.truncated.is_some(),
            end: None,
            went_back: None,
            detached: false,
        }
    }

    /// Ligne de temps de la piste dans l'init en vigueur (échantillons des fragments suivants).
    pub(crate) fn timeline(&self) -> Timeline {
        self.timeline
    }

    /// Nouvel init : la ligne de temps de la piste y change (instant brut et durée des unités
    /// suivantes ; l'instant de présentation vient de la ligne de temps de chaque fragment).
    pub(crate) fn set_timeline(&mut self, timeline: Timeline) {
        self.timeline = timeline;
    }

    /// Nouvel init de piste `track` (codec changé) : piste d'événements selon sa 1re entrée.
    pub(crate) fn set_events(&mut self, track: &Track) {
        let event = track
            .entries
            .first()
            .is_some_and(|e| matches!(e.config, CodecConfig::Event));
        self.events = match self.events.take() {
            Some(ev) if event => Some(EventTrack {
                timescale: track.timescale,
                ..ev
            }),
            _ if event => Some(EventTrack {
                timescale: track.timescale,
                large: false,
                invalid: false,
                boxes: false,
            }),
            _ => None,
        };
    }

    /// Piste d'un film fragmenté : ses échantillons viennent aussi des fragments.
    pub(crate) fn fragmented(mut self) -> Follower<'t> {
        self.ahead = self.ahead.open();
        self
    }

    /// Fin de la dernière unité si la piste est coupée avant sa fin (échantillons au-delà du
    /// fichier, limite des tables) ; `None` sinon ou tant qu'elle n'est pas finie.
    pub(crate) fn cut_end(&mut self) -> Option<i64> {
        let cut = self.ahead.beyond.is_some() || self.truncated;
        if cut && self.finished() {
            Some(self.end.unwrap_or(i64::MIN))
        } else {
            None
        }
    }

    /// Plus aucun échantillon à rendre (ni à venir d'un fragment).
    pub(crate) fn finished(&mut self) -> bool {
        self.ahead.fill(&self.timeline, self.len);
        self.ahead.ended && self.ahead.samples.is_empty()
    }

    /// Unités suivantes, au plus `max`, jusqu'à la première d'instant supérieur à `limit`
    /// (`None` : sans limite) ; en fMP4, le dernier échantillon connu attend le fragment suivant
    /// ([`Ahead::processable`]).
    pub(crate) fn take(&mut self, limit: Option<i64>, max: usize) -> Vec<Unit> {
        let mut out = Vec::new();
        while out.len() < max {
            self.ahead.fill(&self.timeline, self.len);
            if self.ahead.processable() == 0 {
                break;
            }
            let Some(&time) = self.ahead.pts.front() else {
                break;
            };
            if limit.is_some_and(|l| time > l) {
                break;
            }
            let Some((s, time, period)) = self.ahead.pop() else {
                break;
            };
            if period != self.period {
                self.period = period;
                // Nouvelle période : son propre segment.
                if let Some(seg) = self.seg.take()
                    && std::mem::take(&mut self.seg_changed)
                {
                    self.closed.push(seg);
                }
            }
            if self.went_back.is_none() && self.horizon.is_some_and(|h| time < h.time) {
                self.went_back = Some((self.next_seq, false));
            }
            let duration = (self.row.unit == UnitKind::AudioFrame).then(|| {
                let d = self
                    .timeline
                    .duration_common(s.dts, s.dts.saturating_add(u64::from(s.duration)));
                u32::try_from(d.max(0)).unwrap_or(u32::MAX)
            });
            let unit = Unit {
                pid: self.row.pid,
                seq: self.next_seq,
                offset: s.offset,
                size: s.size,
                kind: self.row.unit,
                time_kind: TimeKind::Pts,
                pts33: None,
                raw_time: Some(self.timeline.raw_presentation(s.dts, s.cts_offset)),
                duration,
                samples: Some(Samples {
                    count: s.duration,
                    rate: self.timeline.track_timescale(),
                })
                .filter(|s| duration.is_some() && s.count > 0 && s.rate > 0),
                time: Some(time),
                seg: Some(self.period),
                seg_hint: self.period,
                damaged: false,
            };
            self.next_seq += 1;
            let span = duration.map_or(1, |d| i64::from(d).max(1));
            self.end = Some(self.end.unwrap_or(i64::MIN).max(time.saturating_add(span)));
            self.note(&unit, time);
            out.push(unit);
        }
        self.ahead.trim();
        out
    }

    /// Segment de la piste après l'unité `u`, d'instant `time`.
    fn note(&mut self, u: &Unit, time: i64) {
        match &mut self.seg {
            None => {
                self.seg = Some(TrackSegment {
                    pid: self.row.pid,
                    seg: self.period,
                    anchor_raw33: 0,
                    anchor: time,
                    lo: time,
                    hi: time,
                    first_offset: u.offset,
                    end_offset: None,
                });
                self.seg_changed = true;
            }
            Some(seg) => {
                if time < seg.lo || time > seg.hi {
                    seg.lo = seg.lo.min(time);
                    seg.hi = seg.hi.max(time);
                    self.seg_changed = true;
                }
            }
        }
    }

    /// Segments changés (périodes closes, puis période en cours) et horizon avancé depuis le
    /// dernier appel, à publier avec les unités rendues par [`Self::take`].
    pub(crate) fn marks(&mut self) -> (Vec<TrackSegment>, Option<TrackHorizon>) {
        let mut seg = std::mem::take(&mut self.closed);
        if self.seg_changed {
            self.seg_changed = false;
            seg.extend(self.seg);
        }
        let next = if self.finished() {
            TrackHorizon {
                seg: self.period,
                time: i64::MAX,
                offset: u64::MAX,
            }
        } else {
            let min = self.ahead.min().unwrap_or(i64::MIN);
            TrackHorizon {
                seg: self.period,
                time: self.horizon.map_or(min, |h| h.time.max(min)),
                offset: self.horizon.map_or(0, |h| h.offset),
            }
        };
        let horizon = (self.horizon != Some(next)).then_some(next);
        self.horizon = Some(next);
        (seg, horizon)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use ma_bmff::{BoxPath, SampleEntry};
    use ma_testkit::bmff::{
        EditSpec, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, aac_esds, build,
    };

    use super::*;
    use crate::bmff::media::AHEAD;

    /// MP4 d'une piste AAC de `n` trames de 1 024 à 48 kHz, `elst` à `media_time` 1 024.
    fn aac_plan(n: usize) -> (OtherPlan, u32, u64) {
        let bytes = build(&Mp4Spec {
            ftyp: Some((*b"M4A ", vec![*b"isom"])),
            movie_timescale: 1000,
            tracks: vec![TrackSpec {
                track_id: 9,
                handler: *b"soun",
                timescale: 48_000,
                language: *b"und",
                entries: vec![SampleEntrySpec::Mp4a {
                    esds: aac_esds(&[0x11, 0x90]),
                    rate: 48_000,
                    channels: 2,
                    qt_version: 0,
                }],
                samples: vec![
                    SampleSpec {
                        data: vec![0; 4],
                        duration: 1024,
                        cts: 0,
                        sync: true,
                        entry: 1,
                    };
                    n
                ],
                edits: vec![EditSpec {
                    duration: 0,
                    media_time: 1024,
                    rate: 0x0001_0000,
                }],
                length_size: 0,
            }],
            layout: Layout::MoovFirst,
            co64: false,
            stz2: false,
            emsg: Vec::new(),
            pssh: Vec::new(),
        });
        let never = AtomicBool::new(false);
        let limits = ma_bmff::Limits::default();
        let tree = ma_bmff::read_tree(&bytes, 0..bytes.len() as u64, &limits, &never).unwrap();
        let movie = ma_bmff::parse_movie(&bytes, &tree, &limits, &never).unwrap();
        let track = movie.tracks[0].clone();
        let budget = ma_bmff::SampleBudget::new(&limits);
        let tables =
            ma_bmff::sample_tables(&bytes, &tree, &track, &limits, &budget, &never).unwrap();
        let (kind, unit) = classify(&track);
        let row = TrackRow {
            pid: track.track_id,
            program: 0,
            stream_type: 0,
            kind,
            unit,
        };
        (
            OtherPlan { track, row, tables },
            movie.timescale,
            bytes.len() as u64,
        )
    }

    /// Lots successifs jusqu'à des limites croissantes : instants sous la limite, horizon qui ne
    /// recule jamais et qu'aucune unité suivante ne précède, fin de piste à `i64::MAX`, segment
    /// ancré à la 1re unité et bornes des instants.
    #[test]
    fn follower_horizon_never_passes_a_later_unit() {
        let n = 10_000;
        let (plan, ts, len) = aac_plan(n);
        let mut f = Follower::new(&plan, ts, len, AHEAD);
        let mut units: Vec<Unit> = Vec::new();
        let mut horizons: Vec<(usize, i64)> = Vec::new();
        let mut seg = None;
        let mut limit = -90_000;
        while !f.finished() {
            loop {
                let lot = f.take(Some(limit), 1000);
                assert!(lot.iter().all(|u| u.time.unwrap() <= limit));
                let more = lot.len() == 1000;
                units.extend(lot);
                let (s, h) = f.marks();
                seg = s.last().copied().or(seg);
                if let Some(h) = h {
                    horizons.push((units.len(), h.time));
                }
                if !more {
                    break;
                }
            }
            limit += 45_000;
        }
        assert_eq!(units.len(), n);
        assert!(horizons.windows(2).all(|w| w[0].1 <= w[1].1));
        for &(k, h) in &horizons {
            assert!(units[k..].iter().all(|u| u.time.unwrap() >= h), "{k} {h}");
        }
        assert_eq!(horizons.last().unwrap().1, i64::MAX);
        let seg = seg.unwrap();
        assert_eq!((seg.pid, seg.seg, seg.anchor, seg.lo), (9, 0, -1920, -1920));
        assert_eq!(seg.hi, units[n - 1].time.unwrap());
        assert_eq!(seg.first_offset, units[0].offset);
        // Instants bruts signés, durées en 90 kHz, rangs, aucune unité sans instant.
        assert_eq!(units[0].raw_time, Some(-1024));
        assert_eq!(units[1].raw_time, Some(0));
        assert!(units.iter().enumerate().all(|(i, u)| u.seq == i as u64
            && u.pts33.is_none()
            && u.duration == Some(1920)
            && u.seg == Some(0)));
    }

    /// fMP4 : échantillons versés par les fragments (après ceux des tables), le dernier connu
    /// retenu tant que d'autres peuvent venir ; une nouvelle période ouvre son propre segment.
    #[test]
    fn fragment_samples_hold_back_the_last_and_split_periods() {
        let (plan, ts, len) = aac_plan(2);
        let mut f = Follower::new(&plan, ts, len, AHEAD).fragmented();
        let frag: Vec<ma_bmff::Sample> = (0..3u64)
            .map(|k| ma_bmff::Sample {
                offset: 0,
                size: 4,
                dts: 2048 + 1024 * k,
                cts_offset: 0,
                duration: 1024,
                sync: true,
                entry: 1,
                chunk: 9,
            })
            .collect();
        let tl = f.timeline;
        f.ahead.push_fragment(frag, 1, 1, tl);
        assert_eq!(f.ahead.pushed, 3);
        let units = f.take(None, 100);
        // Tables (2) puis fragment sans son dernier échantillon.
        assert_eq!(units.len(), 4);
        assert!(!f.finished());
        assert_eq!(
            units.iter().map(|u| u.seg).collect::<Vec<_>>(),
            [Some(0), Some(0), Some(1), Some(1)]
        );
        let (segs, _) = f.marks();
        assert_eq!(segs.iter().map(|s| s.seg).collect::<Vec<_>>(), [0, 1]);
        f.ahead.close();
        assert_eq!(f.take(None, 100).len(), 1);
        assert!(f.finished());
        let (segs, h) = f.marks();
        assert_eq!(segs.len(), 1);
        assert_eq!(h.map(|h| (h.seg, h.time)), Some((1, i64::MAX)));
    }

    fn track(handler: [u8; 4], format: [u8; 4], config: CodecConfig) -> Track {
        Track {
            track_id: 1,
            handler,
            timescale: 1000,
            media_duration: 0,
            tkhd_duration: 0,
            language: None,
            width: 0,
            height: 0,
            entries: vec![SampleEntry {
                format,
                original: format,
                config,
                protection: None,
                offset: 0,
                config_offset: None,
                pcm_frame_bytes: None,
                visual: None,
                dovi: None,
                mastering: None,
                content_light: None,
                btrt: None,
                esds_rates: None,
                decl: ma_bmff::DeclOffsets::default(),
            }],
            edits: Vec::new(),
            node: 0,
            path: BoxPath::default(),
        }
    }

    #[test]
    fn tracks_are_classified_by_entry_then_handler() {
        let aac = CodecConfig::Aac {
            object_type: 2,
            rate: 48_000,
            channels: 2,
        };
        let cases = [
            (
                track(*b"soun", *b"mp4a", aac),
                (
                    TrackKind::Audio(Some(AudioCodec::Aac)),
                    UnitKind::AudioFrame,
                ),
            ),
            (
                track(*b"soun", *b"ac-3", CodecConfig::Ac3),
                (
                    TrackKind::Audio(Some(AudioCodec::Ac3)),
                    UnitKind::AudioFrame,
                ),
            ),
            (
                track(*b"soun", *b"ec-3", CodecConfig::Eac3),
                (
                    TrackKind::Audio(Some(AudioCodec::Eac3)),
                    UnitKind::AudioFrame,
                ),
            ),
            (
                track(*b"soun", *b".mp3", CodecConfig::MpegAudio),
                (
                    TrackKind::Audio(Some(AudioCodec::MpegAudio)),
                    UnitKind::AudioFrame,
                ),
            ),
            (
                track(*b"soun", *b"Opus", CodecConfig::Other),
                (TrackKind::Audio(None), UnitKind::Pes),
            ),
            (
                track(*b"text", *b"tx3g", CodecConfig::Other),
                (TrackKind::Subtitles, UnitKind::Pes),
            ),
            (
                track(*b"text", *b"wvtt", CodecConfig::Other),
                (TrackKind::Subtitles, UnitKind::Pes),
            ),
            (
                track(*b"subt", *b"stpp", CodecConfig::Other),
                (TrackKind::Subtitles, UnitKind::Pes),
            ),
            (
                track(*b"clcp", *b"c608", CodecConfig::Other),
                (TrackKind::Subtitles, UnitKind::Pes),
            ),
            (
                track(*b"vide", *b"av01", CodecConfig::Other),
                (TrackKind::VideoOther, UnitKind::Pes),
            ),
            (
                track(*b"meta", *b"evte", CodecConfig::Event),
                (TrackKind::Data, UnitKind::Pes),
            ),
            (
                track(*b"abcd", *b"abcd", CodecConfig::Other),
                (TrackKind::Data, UnitKind::Pes),
            ),
        ];
        for (t, want) in cases {
            assert_eq!(classify(&t), want, "{}", ma_bmff::fourcc_text(t.handler));
        }
    }
}
