//! Images d'une vidéo lues dans l'index par blocs, sous une forme commune au TS et au MP4.

use std::collections::BTreeMap;
use std::ops::Range;

use ma_core::{
    Codec, FrameEntry, Integrity, ParamKind, PictureType, RapKind, Rational, StampFlags,
    StampSource, UnjudgedWhy,
};
use ma_es::{TimingDecl, timing_decl};
use ma_store::ReadLane;
use ma_ts::{TsIndex, VideoIndex};

use super::order::Doubt;
use super::{PAGE, Stopped};
use crate::bmff::{BmffIndex, BmffSample};
use crate::check::{CheckError, Stop};
use crate::syntax::SETS_PAGE;

const HZ_90: Rational = Rational {
    num: 1,
    den: 90_000,
};

/// Écart (90 kHz) au-delà duquel deux images voisines, de deux segments de l'index, ne se suivent pas :
/// le recul qui fait ouvrir un segment à l'index.
const MAX_STEP: u64 = 90_000;

/// Images où chercher un `pic_struct`, et combien en lire à la fois : la première le porte, d'ordinaire.
const PIC_STRUCT_WAIT: u32 = 64;
const PIC_STRUCT_STEP: u32 = 8;

/// Dernier octet d'une image de TS, connu au paquet près.
#[derive(Debug, Clone, Copy)]
pub(crate) struct End {
    pub packet: u64,
    /// 1er octet du paquet où il peut être : l'en-tête de 4 octets, puis les octets d'ES d'avant.
    pub first_byte: u16,
}

/// Image, en ordre de décodage.
#[allow(
    clippy::struct_excessive_bools,
    reason = "faits de l'index, indépendants"
)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pic {
    pub idx: u32,
    pub pres: u32,
    /// Paquet de son début (TS), ou son rang de décodage.
    pub place: u64,
    pub offset: u64,
    /// TS seulement.
    pub end: Option<End>,
    /// PTS et DTS dans `time_base`, déroulés dans leur segment d'index.
    pub pts: i64,
    pub dts: Option<i64>,
    pub time_base: Rational,
    /// PTS (90 kHz) dans le repère commun avec l'audio.
    pub common: i64,
    /// Durée affichée, en trames ; 0 : inconnue.
    pub shown: u8,
    /// HEVC : affichée trame par trame ([`StampFlags::AS_FIELDS`]).
    pub as_fields: bool,
    /// Champs codés dans deux access units.
    pub pair: bool,
    pub damaged: bool,
    /// Son début est perdu, et la cause à dire : elle ne sert de référence à aucun calcul.
    pub start_lost: Option<UnjudgedWhy>,
    /// `Unknown` : `pts` n'est qu'une clé de rangement.
    pub pts_source: StampSource,
    /// `None` hors d'un TS.
    pub stamps: Option<StampFlags>,
    pub period: u32,
    /// Des images manquent juste avant elle (fMP4).
    pub gap: bool,
    /// Ses PTS ne suivent pas ceux de l'image d'avant : l'index a ouvert un segment (TS).
    pub reset: bool,
    /// Ce que [`Reader`] a ajouté à ses horodatages pour raccorder les segments de l'index.
    pub joined: i64,
    pub kind: PictureType,
}

impl Pic {
    /// DTS qui peut situer d'autres images.
    pub(crate) fn sure_dts(&self) -> Option<i64> {
        self.dts.filter(|_| self.start_lost.is_none())
    }

    /// Le PTS est estimé par l'index, ou celui du second champ, dont le premier n'a rien à lui.
    pub(crate) fn doubt(&self) -> Doubt {
        match self.stamps {
            // Rien ne se juge d'elle, ni des images proches ([`Cut::Hole`](super::order::Cut)).
            _ if self.start_lost.is_some() => Doubt::None,
            Some(s) if !s.pts() => Doubt::Estimated,
            Some(s) if self.pair && !s.own_pes() => Doubt::SecondField,
            _ => Doubt::None,
        }
    }
}

/// Vidéo lue dans son index.
#[derive(Clone, Copy)]
pub(crate) enum Pictures<'a> {
    Ts { index: &'a TsIndex, pid: u16 },
    Bmff { index: &'a BmffIndex, track: u32 },
}

impl Pictures<'_> {
    pub(crate) fn track(&self) -> u32 {
        match *self {
            Pictures::Ts { pid, .. } => pid.into(),
            Pictures::Bmff { track, .. } => track,
        }
    }

    pub(crate) fn count(&self) -> u32 {
        match *self {
            Pictures::Ts { index, pid } => index.with_video(pid, VideoIndex::published),
            Pictures::Bmff { index, track } => Some(index.published(track)),
        }
        .unwrap_or(0)
    }

    /// Codec de l'image `idx`.
    pub(crate) fn codec(&self, idx: u32) -> Option<Codec> {
        match *self {
            Pictures::Ts { index, pid } => index.with_video(pid, VideoIndex::codec),
            Pictures::Bmff { index, track } => index.codec_at(track, idx).or_else(|| {
                let videos = index.videos();
                videos.iter().find(|v| v.0 == track).map(|v| v.1)
            }),
        }
    }

    /// Images `range`, lues d'un bloc.
    pub(crate) fn read(&self, range: Range<u32>) -> Result<Vec<Pic>, Stop> {
        let mut out = Vec::with_capacity(range.len());
        let missing = |idx| {
            Stop::Failed(CheckError::MissingEntry {
                track: self.track(),
                decode_idx: idx,
            })
        };
        let entries: Vec<Option<FrameEntry>> = match *self {
            Pictures::Ts { index, pid } => index
                .with_video(pid, |v| range.clone().map(|i| v.entry(i)).collect())
                .unwrap_or_default(),
            Pictures::Bmff { index, track } => {
                range.clone().map(|i| index.entry(track, i)).collect()
            }
        };
        let mut entries = entries.into_iter().flatten();
        match *self {
            Pictures::Ts { index, pid } => {
                let aus = index.aus_on(ReadLane::Analysis, pid, range.clone())?;
                for (idx, au) in range.clone().zip(aus) {
                    let e = entries.next().ok_or_else(|| missing(idx))?;
                    let packet = au.packet_index + u64::from(au.packet_span);
                    out.push(Pic {
                        idx,
                        pres: e.pres_idx,
                        place: au.packet_index,
                        offset: au.start.packet_offset,
                        end: Some(End {
                            packet,
                            first_byte: au.end.skip.saturating_add(3).min(187),
                        }),
                        pts: au.pts_raw,
                        dts: au.dts,
                        time_base: HZ_90,
                        common: au.pts_raw,
                        shown: au.display_fields,
                        as_fields: au.stamps.as_fields(),
                        pair: au.fields == 2,
                        damaged: au.damaged,
                        start_lost: match au.integrity {
                            Integrity::StartLost(l) => Some(UnjudgedWhy::of_lost(l.why)),
                            Integrity::Whole | Integrity::Damaged => None,
                        },
                        pts_source: au.pts_source,
                        stamps: Some(au.stamps),
                        period: 0,
                        gap: false,
                        reset: false,
                        joined: 0,
                        kind: e.picture,
                    });
                }
            }
            Pictures::Bmff { index, track } => {
                let conf = index.conf(track).ok_or_else(|| missing(range.start))?;
                let samples = index.samples_on(ReadLane::Analysis, track, range.clone())?;
                for (idx, s) in range.clone().zip(samples) {
                    let e = entries.next().ok_or_else(|| missing(idx))?;
                    out.push(Pic {
                        idx,
                        pres: e.pres_idx,
                        place: idx.into(),
                        offset: s.offset,
                        end: None,
                        pts: s.dts_raw.saturating_add(s.cts_offset.into()),
                        dts: Some(s.dts_raw),
                        time_base: Rational {
                            num: 1,
                            den: conf.timescale_of(&s).max(1).into(),
                        },
                        common: e.pts,
                        shown: s.display_fields,
                        as_fields: s.flags & BmffSample::AS_FIELDS != 0,
                        pair: false,
                        damaged: false,
                        start_lost: None,
                        pts_source: StampSource::Read,
                        stamps: None,
                        period: s.period,
                        gap: s.after_gap(),
                        reset: false,
                        joined: 0,
                        kind: e.picture,
                    });
                }
            }
        }
        if out.len() < range.len() {
            return Err(missing(
                range
                    .start
                    .saturating_add(u32::try_from(out.len()).unwrap_or(u32::MAX)),
            ));
        }
        Ok(out)
    }

    /// `pic_struct` de l'image `idx`, à sa famille près (0 : trames ensemble ; 3 : l'une après l'autre), ou de
    /// la première qui le dit avant le point d'accès suivant, où la séquence peut changer.
    fn pic_struct(&self, idx: u32) -> Result<Option<u8>, Stop> {
        let end = idx.saturating_add(PIC_STRUCT_WAIT).min(self.count());
        for from in (idx..end).step_by(PIC_STRUCT_STEP as usize) {
            let to = from.saturating_add(PIC_STRUCT_STEP).min(end);
            for p in self.read(from..to)? {
                if p.idx > idx && self.rap(p.idx) {
                    return Ok(None);
                }
                if p.shown > 0 {
                    return Ok(Some(if p.as_fields { 3 } else { 0 }));
                }
            }
        }
        Ok(None)
    }

    fn rap(&self, idx: u32) -> bool {
        let entry = match *self {
            Pictures::Ts { index, pid } => index.with_video(pid, |v| v.entry(idx)).flatten(),
            Pictures::Bmff { index, track } => index.entry(track, idx),
        };
        entry.is_some_and(|e| e.rap != RapKind::None)
    }

    /// Premier point d'accès ; `None` : l'index n'en a aucun. Rien ne dit alors que la vidéo commence avant
    /// ses images, qui se jugent toutes.
    pub(crate) fn first_access(&self, stopped: Stopped<'_>) -> Result<Option<u32>, Stop> {
        let is = |e: Option<FrameEntry>| e.is_some_and(|e| e.rap != RapKind::None);
        let count = self.count();
        for from in (0..count).step_by(PAGE as usize) {
            stopped()?;
            let mut range = from..count.min(from.saturating_add(PAGE));
            let found = match *self {
                Pictures::Ts { index, pid } => index
                    .with_video(pid, |v| range.find(|&i| is(v.entry(i))))
                    .flatten(),
                Pictures::Bmff { index, track } => range.find(|&i| is(index.entry(track, i))),
            };
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    /// Première image dont le début est reçu ; 0 si aucune ne l'est.
    pub(crate) fn first_received(&self) -> u32 {
        let lost = |i: &u32| match *self {
            Pictures::Ts { index, pid } => index
                .with_video(pid, |v| v.entry(*i))
                .flatten()
                .is_some_and(|e| e.start_lost),
            Pictures::Bmff { .. } => false,
        };
        (0..self.count()).find(|i| !lost(i)).unwrap_or(0)
    }

    /// Octet du fichier où commence l'image `idx`.
    pub(crate) fn offset(&self, idx: u32) -> Result<Option<u64>, Stop> {
        Ok(match *self {
            Pictures::Ts { index, pid } => index
                .au_on(ReadLane::Analysis, pid, idx)?
                .map(|au| au.start.packet_offset),
            Pictures::Bmff { index, track } => index
                .sample_on(ReadLane::Analysis, track, idx)?
                .map(|s| s.offset),
        })
    }
}

/// Lit les images dans l'ordre et raccorde les PTS d'un segment de l'index à l'autre.
///
/// L'index repart de zéro au point d'accès qui suit une annonce, même si les PTS du flux continuent.
pub(crate) struct Reader<'a> {
    pictures: Pictures<'a>,
    /// 1res images des segments de l'index, à venir.
    resets: std::iter::Peekable<std::vec::IntoIter<u32>>,
    shift: i64,
    last: Option<i64>,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(pictures: Pictures<'a>) -> Reader<'a> {
        let segments = match pictures {
            Pictures::Ts { index, pid } => index.segments(pid),
            Pictures::Bmff { .. } => Vec::new(),
        };
        let resets: Vec<_> = segments.iter().map(|s| s.first_decode_idx).collect();
        Reader {
            pictures,
            resets: resets.into_iter().peekable(),
            shift: 0,
            last: None,
        }
    }

    /// Reprend à l'image `idx`, avec l'état de [`Reader::state_after`] la précédente.
    pub(crate) fn resume(&mut self, idx: u32, shift: i64, last: Option<i64>) {
        while self.resets.next_if(|&i| i < idx).is_some() {}
        (self.shift, self.last) = (shift, last);
    }

    /// État juste après l'image `prev`, déjà lue, même si d'autres l'ont été depuis.
    pub(crate) fn state_after(&self, prev: &Pic) -> Result<(i64, Option<i64>), Stop> {
        let raw = self.peek(prev.idx)?.pts;
        Ok((prev.pts.saturating_sub(raw), Some(prev.pts)))
    }

    /// Image `idx`, telle que l'index la donne.
    pub(crate) fn peek(&self, idx: u32) -> Result<Pic, Stop> {
        let end = idx.saturating_add(1);
        let missing = CheckError::MissingEntry {
            track: self.pictures.track(),
            decode_idx: idx,
        };
        let mut pics = self.pictures.read(idx..end)?;
        pics.pop().ok_or(Stop::Failed(missing))
    }

    pub(crate) fn read(&mut self, range: Range<u32>) -> Result<Vec<Pic>, Stop> {
        const HALF: i64 = 1 << 32;
        let mut pics = self.pictures.read(range)?;
        for p in pics.iter_mut().filter(|p| p.stamps.is_some()) {
            let mut opens = false;
            while self.resets.next_if(|&i| i <= p.idx).is_some() {
                opens = true;
            }
            if let Some(last) = self.last.filter(|_| opens) {
                // Écart sur 33 bits, comme dans le flux.
                let gap = p.pts.wrapping_sub(last).wrapping_add(HALF);
                let gap = gap.rem_euclid(2 * HALF) - HALF;
                self.shift = last.saturating_add(gap).saturating_sub(p.pts);
                p.reset = gap.unsigned_abs() > MAX_STEP;
            }
            p.pts = p.pts.saturating_add(self.shift);
            p.dts = p.dts.map(|t| t.saturating_add(self.shift));
            p.common = p.pts;
            p.joined = self.shift;
            if p.pts_source != StampSource::Unknown {
                self.last = Some(p.pts);
            }
        }
        Ok(pics)
    }
}

/// Ce que les jeux de paramètres d'une vidéo déclarent du temps.
#[derive(Debug, Default)]
pub(crate) struct Declared {
    /// Seulement si tous disent la même cadence, fixe.
    pub rate: Option<Rational>,
    /// Deux cadences fixes différentes.
    pub several: bool,
    /// HEVC : cette cadence dépend de `pic_struct`, lu dans une seule image par jeu.
    pub by_pic_struct: bool,
    /// (1re image, faible délai déclaré à partir d'elle), par image croissante.
    low_delay: Vec<(u32, bool)>,
}

impl Declared {
    pub(crate) fn read(pictures: &Pictures<'_>, stopped: Stopped<'_>) -> Result<Declared, Stop> {
        let store = match pictures {
            Pictures::Ts { index, .. } => index.store(),
            Pictures::Bmff { index, .. } => index.store(),
        };
        let mut out = Declared::default();
        let mut vps = BTreeMap::new();
        // Faible délai de chaque jeu en vigueur, par identifiant.
        let mut low = BTreeMap::new();
        let (mut after, mut fixed, mut unsaid) = (None, None, false);
        loop {
            stopped()?;
            let rows =
                store.param_sets_all_on(ReadLane::Analysis, pictures.track(), after, SETS_PAGE)?;
            let last = rows.len() < SETS_PAGE as usize;
            after = rows.last().map(|r| r.serial.into()).or(after);
            for row in rows {
                match row.kind {
                    ParamKind::Vps => {
                        vps.insert(row.id, (row.serial, row.bytes));
                    }
                    ParamKind::Sps | ParamKind::Mpeg2Sequence => {
                        let Some(codec) = pictures.codec(row.decode_idx) else {
                            continue;
                        };
                        let of = vps.values().find(|v| Some(v.0) == row.dep);
                        let vps = of.map(|v| &v.1[..]);
                        let mut decl = timing_decl(codec, vps, &row.bytes, None);
                        if decl.is_some_and(|d| d.wants_pic_struct)
                            && let Some(shown) = pictures.pic_struct(row.decode_idx)?
                        {
                            decl = timing_decl(codec, vps, &row.bytes, Some(shown));
                            out.by_pic_struct = true;
                        }
                        let TimingDecl {
                            frame_rate,
                            low_delay,
                            ..
                        } = decl.unwrap_or(TimingDecl {
                            frame_rate: None,
                            low_delay: false,
                            wants_pic_struct: false,
                        });
                        let rate =
                            frame_rate.and_then(|r| Rational::reduced(r.num.into(), r.den.into()));
                        match (rate, fixed) {
                            (None, _) => unsaid = true,
                            (Some(r), Some(f)) if r != f => out.several = true,
                            _ => fixed = rate,
                        }
                        low.insert(row.id, low_delay);
                        let now = low.values().any(|&l| l);
                        if out.low_delay.last().is_some_and(|l| l.1) != now {
                            out.low_delay.push((row.decode_idx, now));
                        }
                    }
                    ParamKind::Pps | ParamKind::Mpeg2Gop => {}
                }
            }
            if last {
                break;
            }
        }
        out.rate = fixed.filter(|_| !unsaid && !out.several);
        Ok(out)
    }

    pub(crate) fn low_delay(&self, idx: u32) -> bool {
        let i = self.low_delay.partition_point(|l| l.0 <= idx);
        i.checked_sub(1).is_some_and(|i| self.low_delay[i].1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un flux hostile remplit chaque jeu : une page tient quand même en peu de mémoire.
    #[test]
    fn a_page_of_parameter_sets_is_small() {
        assert!(SETS_PAGE as usize * ma_es::MAX_PARAM_SET_BYTES <= 4 << 20);
    }
}
