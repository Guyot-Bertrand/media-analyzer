//! Liste des fragments d'un MP4 fragmenté ([`FragmentList`]) : une ligne par `moof` lu
//! ([`FragmentRow`]), publiée par la passe d'indexation au fil des fragments (spec M8 §3.4,
//! MP4.PARSE.03).
//!
//! La liste vit en mémoire (environ 120 octets par ligne) et ne grandit plus au-delà de
//! [`MAX_FRAGMENTS`] lignes (24 Mo à la borne, spec M8 §10) : l'indexation continue, le
//! dépassement est signalé une fois (`mp4-too-many-fragments`, avertissement).

use std::ops::Range;
use std::sync::{PoisonError, RwLock};

/// Lignes de la liste au plus.
pub const MAX_FRAGMENTS: u32 = 200_000;

/// Fragment lu : boîtes qui précèdent son `moof` (`styp`, `sidx`, `emsg`…), le `moof` et son
/// `mdat`.
#[derive(Debug, Clone, PartialEq)]
pub struct FragmentRow {
    /// Rang du fragment dans le fichier (à partir de 0).
    pub index: u32,
    /// De la 1re boîte après le fragment précédent (ou après le `moov`) à la fin du `mdat` ; fin
    /// annoncée, qui peut dépasser le fichier.
    pub range: Range<u64>,
    pub moof_offset: u64,
    /// `sequence_number` de `mfhd`.
    pub sequence: Option<u32>,
    /// Période (discontinuités d'une source segmentée ; 0 pour un fichier).
    pub period: u32,
    /// `track_ID` des `traf` tels que lus dans le fichier, dans l'ordre du `moof`.
    pub tracks: Vec<u32>,
    /// Instant de présentation de son 1er échantillon (le plus petit), en secondes dans
    /// l'horloge commune (listes d'édition comprises), et somme des durées de ses échantillons,
    /// pour la piste de référence (toutes ses `traf` du `moof`) : la 1re vidéo lue qu'il porte,
    /// sinon sa 1re piste connue ; `None` sans échantillon de cette piste.
    pub start_s: Option<f64>,
    pub duration_s: Option<f64>,
    /// Échantillons de toutes ses pistes.
    pub samples: u32,
    /// `emsg` qui le précèdent ou qui suivent son `moof`.
    pub emsg: u32,
    /// Rang de décodage de sa 1re image de la 1re piste vidéo ; `None` s'il n'en porte pas.
    pub first_frame: Option<u32>,
    /// Instant de décodage de son 1er échantillon de la piste de référence (son `tfdt`, ou la
    /// suite du fragment précédent), en secondes dans l'horloge commune : fin du précédent de
    /// la piste plus sa durée sans trou ni recouvrement (frise des fragments).
    pub decode_s: Option<f64>,
    /// Piste de référence (celle de `start_s`, `decode_s` et `duration_s`), sous l'identifiant
    /// du 1er init si un nouvel init l'a renumérotée.
    pub track: Option<u32>,
    /// La 1re `traf` de la piste de référence porte un `tfdt`.
    pub tfdt: bool,
    /// Le 1er échantillon (ordre de décodage) de la piste de référence est un point d'accès.
    pub rap: bool,
    /// Un `sidx` précède le `moof`.
    pub sidx: bool,
    /// Rangs de 1er niveau (portée fichier) de ses boîtes, de la 1re de `range` à la dernière
    /// (fin exclue) ; `None` pour une variante, ou si le 1er niveau ne se lit pas d'une boîte à
    /// la suivante jusqu'à lui (ni pour les fragments qui suivent).
    pub ranks: Option<Range<u32>>,
    /// Rang de 1er niveau de son `moof` (mêmes conditions).
    pub moof_rank: Option<u32>,
}

/// Liste des fragments, lisible pendant l'indexation (voir le module).
#[derive(Debug)]
pub struct FragmentList {
    rows: RwLock<Vec<FragmentRow>>,
    cap: u32,
}

impl Default for FragmentList {
    fn default() -> FragmentList {
        FragmentList::with_cap(MAX_FRAGMENTS)
    }
}

impl FragmentList {
    /// Liste bornée à `cap` lignes (au plus [`MAX_FRAGMENTS`]).
    #[must_use]
    pub fn with_cap(cap: u32) -> FragmentList {
        FragmentList {
            rows: RwLock::new(Vec::new()),
            cap: cap.min(MAX_FRAGMENTS),
        }
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Vec<FragmentRow>> {
        self.rows.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lignes publiées.
    #[must_use]
    pub fn len(&self) -> u32 {
        u32::try_from(self.read().len()).unwrap_or(u32::MAX)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.read().is_empty()
    }

    /// Borne de la liste.
    #[must_use]
    pub fn cap(&self) -> u32 {
        self.cap
    }

    /// Lignes `from..from + count` (celles qui existent).
    #[must_use]
    pub fn rows(&self, from: u32, count: u32) -> Vec<FragmentRow> {
        let rows = self.read();
        let start = (from as usize).min(rows.len());
        let end = start.saturating_add(count as usize).min(rows.len());
        rows[start..end].to_vec()
    }

    /// Ligne dont la plage contient `offset` ; `None` hors de tout fragment listé.
    #[must_use]
    pub fn locate(&self, offset: u64) -> Option<u32> {
        let rows = self.read();
        let k = rows.partition_point(|r| r.range.start <= offset);
        let r = rows.get(k.checked_sub(1)?)?;
        (offset < r.range.end).then_some(r.index)
    }

    /// 1re image des fragments dont le `moof` est dans `range` (un segment peut en avoir plusieurs,
    /// dont certains sans vidéo) : la 1re à y commencer, dans l'ordre de décodage.
    #[must_use]
    pub fn first_frame_in(&self, range: &Range<u64>) -> Option<u32> {
        let rows = self.read();
        let k = rows.partition_point(|r| r.moof_offset < range.start);
        rows[k..]
            .iter()
            .take_while(|r| r.moof_offset < range.end)
            .find_map(|r| r.first_frame)
    }

    /// Point de départ d'un parcours du 1er niveau vers le rang `rank` : début et 1er rang du
    /// dernier fragment rangé qui commence au plus à `rank` ; `None` avant le 1er.
    #[must_use]
    pub fn seek_rank(&self, rank: u32) -> Option<(u64, u32)> {
        let rows = self.read();
        let k = rows.partition_point(|r| r.ranks.as_ref().is_some_and(|x| x.start <= rank));
        let r = rows.get(k.checked_sub(1)?)?;
        Some((r.range.start, r.ranks.as_ref()?.start))
    }

    /// Point de départ d'un parcours du 1er niveau vers l'offset `offset` : début et 1er rang
    /// du dernier fragment rangé qui commence au plus à `offset` ; `None` avant le 1er.
    #[must_use]
    pub fn seek_offset(&self, offset: u64) -> Option<(u64, u32)> {
        let rows = self.read();
        let k = rows.partition_point(|r| r.ranks.is_some() && r.range.start <= offset);
        let r = rows.get(k.checked_sub(1)?)?;
        Some((r.range.start, r.ranks.as_ref()?.start))
    }

    /// Ajoute `row` ; faux si la borne est atteinte (ligne non gardée).
    pub(crate) fn push(&self, row: FragmentRow) -> bool {
        let mut rows = self.rows.write().unwrap_or_else(PoisonError::into_inner);
        if rows.len() >= self.cap as usize {
            return false;
        }
        rows.push(row);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(index: u32, range: Range<u64>) -> FragmentRow {
        FragmentRow {
            index,
            moof_offset: range.start,
            range,
            sequence: Some(index + 1),
            period: 0,
            tracks: vec![1],
            start_s: None,
            duration_s: None,
            samples: 1,
            emsg: 0,
            first_frame: Some(index),
            decode_s: None,
            track: Some(1),
            tfdt: true,
            rap: true,
            sidx: false,
            ranks: Some(index * 3..index * 3 + 3),
            moof_rank: Some(index * 3 + 1),
        }
    }

    #[test]
    fn seek_by_rank_and_offset() {
        let list = FragmentList::with_cap(10);
        assert_eq!(list.seek_rank(5), None);
        assert!(list.push(row(0, 100..200)));
        assert!(list.push(row(1, 200..300)));
        let mut unranked = row(2, 300..400);
        unranked.ranks = None;
        assert!(list.push(unranked));
        assert_eq!(list.seek_rank(0), Some((100, 0)));
        assert_eq!(list.seek_rank(2), Some((100, 0)));
        assert_eq!(list.seek_rank(3), Some((200, 3)));
        assert_eq!(list.seek_rank(1_000), Some((200, 3)));
        assert_eq!(list.seek_offset(99), None);
        assert_eq!(list.seek_offset(250), Some((200, 3)));
        assert_eq!(list.seek_offset(350), Some((200, 3)));
    }

    #[test]
    fn first_frame_of_a_range() {
        let list = FragmentList::with_cap(10);
        // Segment 100..300 : `moof` audio puis vidéo ; 300..500 : deux `moof` vidéo ; 500..600 :
        // audio seul ; 600..700 : vidéo.
        let frames = [None, Some(0), Some(5), Some(9), None, Some(12)];
        for (i, f) in (0u32..).zip(frames) {
            let start = 100 * (u64::from(i) + 1);
            let mut r = row(i, start..start + 100);
            // `styp` avant le `moof`.
            r.moof_offset += 24;
            r.first_frame = f;
            assert!(list.push(r));
        }
        let first = |a, b| list.first_frame_in(&(a..b));
        assert_eq!(first(100, 300), Some(0));
        assert_eq!(first(300, 500), Some(5));
        assert_eq!(first(500, 600), None);
        assert_eq!(first(500, u64::MAX), Some(12));
        assert_eq!(first(300, 300), None);
        assert_eq!(first(700, 800), None);
    }

    #[test]
    fn rows_locate_and_cap() {
        let list = FragmentList::with_cap(3);
        assert!(list.push(row(0, 100..200)));
        assert!(list.push(row(1, 200..300)));
        // Trou entre deux fragments (boîte inconnue sautée).
        assert!(list.push(row(2, 350..400)));
        assert!(!list.push(row(3, 400..500)));
        assert_eq!(list.len(), 3);
        assert_eq!(list.locate(99), None);
        assert_eq!(list.locate(100), Some(0));
        assert_eq!(list.locate(299), Some(1));
        assert_eq!(list.locate(320), None);
        assert_eq!(list.locate(399), Some(2));
        assert_eq!(list.locate(400), None);
        assert_eq!(list.rows(1, 10).len(), 2);
        assert_eq!(list.rows(5, 1), Vec::new());
        assert_eq!(list.rows(0, u32::MAX).len(), 3);
    }
}
