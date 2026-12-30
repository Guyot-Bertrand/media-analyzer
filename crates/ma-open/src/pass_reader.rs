//! Lecteur d'une passe de contrôle ([`PassReader`]) : un segment d'une ressource segmentée qui n'est
//! plus joignable ne fait pas échouer toute la passe. Ses images sont sautées, et dites avec la vraie
//! cause ; le reste est contrôlé.
//!
//! Les segments sont en cache après l'indexation : la passe ne les redemande au réseau que si le
//! cache a dû les lâcher. Un segment perdu n'est redemandé qu'une fois par passe, et n'est jamais
//! marqué absent dans la table : la navigation peut encore l'obtenir.
//!
//! La passe échoue quand même, avec l'erreur du réseau, si la lecture est annulée ou refusée
//! (certificat, règle d'origine), si le serveur ne rend pas [`MAX_FAILURES`] segments de suite, sans
//! réponse ou avec un statut d'erreur (le parcourir en entier ne servirait à rien, et chaque silence
//! coûte un délai entier ; un segment lu au cache entre deux ne compte pas), ou si rien n'a pu être lu
//! ([`PassReader::nothing_read`]). Hors d'une ressource segmentée, toute erreur est rendue telle quelle.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ma_io::{IoError, NetErrorKind, ReadAt};

use crate::check::copy_io;
use crate::ott::{Piece, SegmentTable};

/// Segments de suite que le serveur ne rend pas (sans réponse, ou statut d'erreur), au-delà desquels la
/// passe échoue.
const MAX_FAILURES: u32 = 3;
/// Octets lus d'un coup : l'annulation est consultée entre deux blocs, même sur un partage lent.
const READ_BLOCK: usize = 1 << 20;
/// Identifiant (`IoError::InvalidData`) d'une lecture qui touche un segment perdu.
pub(crate) const SEGMENT_UNREACHABLE: &str = "segment-unreachable";

/// Segment perdu pour la passe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LostSegment {
    /// Rang dans la table.
    pub index: u32,
    /// Numéro montré (celui de la playlist ou du MPD).
    pub number: u64,
    pub kind: NetErrorKind,
    /// L'échec vient d'une copie locale, qui le redira.
    pub settled: bool,
}

#[derive(Default)]
struct State {
    /// Segments perdus : erreur rendue de nouveau, sans autre requête.
    lost: BTreeMap<u32, IoError>,
    /// Segments de suite que le serveur n'a pas rendus, depuis le dernier qu'il a rendu.
    failures: u32,
    /// Morceaux rendus par le serveur, vus jusqu'ici ([`SegmentTable::fetched`]).
    fetched: u64,
    read: bool,
    /// Erreur qui arrête la passe.
    fatal: Option<IoError>,
}

impl State {
    /// Un segment venu du serveur depuis la dernière fois remet le compte à zéro ; un segment resté en
    /// cache ne dit rien du serveur.
    fn answered(&mut self, table: &SegmentTable) {
        let now = table.fetched();
        if now != self.fetched {
            (self.fetched, self.failures) = (now, 0);
        }
    }
}

pub(crate) struct PassReader {
    inner: Arc<dyn ReadAt>,
    /// `None` : ressource d'un seul tenant.
    table: Option<Arc<SegmentTable>>,
    /// Annulation de la passe : une lecture en cours s'arrête aussi.
    stop: Arc<AtomicBool>,
    state: Mutex<State>,
}

impl PassReader {
    pub fn new(
        inner: Arc<dyn ReadAt>,
        table: Option<Arc<SegmentTable>>,
        stop: Arc<AtomicBool>,
    ) -> PassReader {
        PassReader {
            inner,
            table,
            stop,
            state: Mutex::default(),
        }
    }

    /// Jeton d'annulation de la passe.
    pub fn stop(&self) -> &Arc<AtomicBool> {
        &self.stop
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Des octets manquent entre `from` et `to` : un segment absent les sépare.
    pub fn lost_between(&self, from: u64, to: u64) -> bool {
        let Some(t) = &self.table else {
            return false;
        };
        let disc = t.discontinuities();
        let mut at = from;
        while let Some((next, lost)) = disc.next_after(at).filter(|d| d.0 <= to) {
            if lost {
                return true;
            }
            at = next;
        }
        false
    }

    /// Le segment perdu que touche la lecture `[from, to)`, en échec avec `e` ; `Err` : l'erreur
    /// arrête la passe.
    pub fn absorb(&self, e: IoError, (from, to): (u64, u64)) -> Result<LostSegment, IoError> {
        let Some(table) = &self.table else {
            return Err(e);
        };
        let s = self.state();
        if s.fatal.is_some() {
            return Err(e);
        }
        let first = s.lost.iter().find(|(i, _)| {
            let v = &table.fixed(**i).virt;
            v.start < to && from < v.end
        });
        let Some((&index, _)) = first else {
            return Err(e);
        };
        let kind = match e {
            IoError::Net { kind, .. } => kind,
            IoError::Truncated { .. } => NetErrorKind::Protocol,
            _ => return Err(e),
        };
        Ok(LostSegment {
            index,
            number: table.fixed(index).shown_number(),
            kind,
            settled: table.is_settled(index),
        })
    }

    /// Des segments sont perdus et aucun octet n'a pu être lu : l'erreur du 1er.
    pub fn nothing_read(&self) -> Option<IoError> {
        let s = self.state();
        s.lost.values().next().filter(|_| !s.read).map(copy_io)
    }

    /// Erreur du réseau qui arrête la passe, s'il y en a une.
    pub fn fatal(&self) -> Option<IoError> {
        self.state().fatal.as_ref().map(copy_io)
    }

    /// Des octets ont été lus, au cache ou au serveur.
    fn served(&self) {
        let mut s = self.state();
        s.read = true;
        if let Some(table) = &self.table {
            s.answered(table);
        }
    }

    /// Range l'échec `e` d'une lecture à partir de `offset`.
    fn failed(&self, offset: u64, e: &IoError) {
        let Some(table) = &self.table else { return };
        let mut s = self.state();
        s.answered(table);
        let refused = match e {
            IoError::Net { kind, .. } => match kind {
                NetErrorKind::Unreachable | NetErrorKind::Timeout | NetErrorKind::Status(_) => true,
                // Copie locale : le segment suivant ne coûte aucune attente.
                NetErrorKind::Protocol
                | NetErrorKind::TooLarge
                | NetErrorKind::NotCopied(_)
                | NetErrorKind::CopyAltered => false,
                NetErrorKind::Cancelled | NetErrorKind::Certificate | NetErrorKind::Refused => {
                    s.fatal.get_or_insert_with(|| copy_io(e));
                    return;
                }
            },
            IoError::Truncated { .. } => false,
            _ => return,
        };
        let at = self.inner.failure_start(offset).unwrap_or(offset);
        let Some(Piece::Seg(i)) = table.piece_at(at) else {
            return;
        };
        if s.lost.insert(i, copy_io(e)).is_none() && refused {
            s.failures += 1;
            if s.failures >= MAX_FAILURES {
                s.fatal.get_or_insert_with(|| copy_io(e));
            }
        }
    }
}

impl ReadAt for PassReader {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        if let Some(table) = &self.table {
            let end = offset.saturating_add(buf.len() as u64);
            let s = self.state();
            if let Some(e) = &s.fatal {
                return Err(copy_io(e));
            }
            let known = s.lost.iter().find(|(i, _)| {
                let v = &table.fixed(**i).virt;
                v.start < end && offset < v.end
            });
            if let Some((_, e)) = known {
                return Err(copy_io(e));
            }
        }
        let mut done = 0;
        for block in buf.chunks_mut(READ_BLOCK) {
            if self.stop.load(Ordering::SeqCst) {
                return Err(IoError::Net {
                    kind: NetErrorKind::Cancelled,
                    url: String::new(),
                });
            }
            let at = offset + done as u64;
            let n = self
                .inner
                .read_until(at, block, &self.stop)
                .inspect_err(|e| self.failed(at, e))?;
            if n > 0 {
                self.served();
            }
            done += n;
            if n < block.len() {
                break;
            }
        }
        Ok(done)
    }

    /// Jamais de reprise ici : elle marquerait le segment absent pour tout le fichier.
    fn resume_point(&self, _: u64) -> Option<u64> {
        None
    }

    fn failure_start(&self, offset: u64) -> Option<u64> {
        let table = self.table.as_ref()?;
        let known = self.state().lost.keys().find_map(|&i| {
            let v = &table.fixed(i).virt;
            (offset < v.end).then_some(v.start)
        });
        match (known, self.inner.failure_start(offset)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use ma_store::Workspace;

    use super::*;
    use crate::ott::{Fixed, SegmentOrigin};

    const SEG: u64 = 100;

    /// Segments de 100 octets ; `kinds[i]` : ce que rend une lecture du segment `i`.
    struct Net {
        kinds: Vec<Option<NetErrorKind>>,
        /// Segments gardés par le cache.
        cached: Vec<u64>,
        requests: AtomicU32,
        table: Option<Arc<SegmentTable>>,
    }

    impl ReadAt for Net {
        fn len(&self) -> u64 {
            SEG * self.kinds.len() as u64
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
            let last = offset + buf.len() as u64 - 1;
            for i in offset / SEG..=last / SEG {
                if let Some(kind) = &self.kinds[usize::try_from(i).unwrap()] {
                    self.requests.fetch_add(1, Ordering::SeqCst);
                    return Err(IoError::Net {
                        kind: kind.clone(),
                        url: format!("http://127.0.0.1/{i}"),
                    });
                }
            }
            if let Some(t) = &self.table
                && !self.cached.contains(&(offset / SEG))
            {
                t.count_fetched();
            }
            Ok(buf.len())
        }

        fn failure_start(&self, offset: u64) -> Option<u64> {
            let from = usize::try_from(offset / SEG).unwrap();
            let next = self.kinds[from..].iter().position(Option::is_some)?;
            Some((from + next) as u64 * SEG)
        }
    }

    fn reader(kinds: Vec<Option<NetErrorKind>>) -> (Arc<Net>, PassReader) {
        reader_cached(kinds, Vec::new())
    }

    fn reader_cached(kinds: Vec<Option<NetErrorKind>>, cached: Vec<u64>) -> (Arc<Net>, PassReader) {
        let cache = Arc::new(Workspace::temporary().unwrap())
            .create_seg_cache()
            .unwrap();
        let fixed = (0..kinds.len() as u64)
            .map(|i| Fixed {
                seq: 40 + i,
                url: format!("http://127.0.0.1/{i}").parse().unwrap(),
                origin: SegmentOrigin::Computed,
                declared_start: None,
                declared_duration: None,
                virt: i * SEG..(i + 1) * SEG,
                source_range: None,
                whole: true,
                discontinuity: false,
                gap: false,
                key: None,
                init: None,
                init_change: false,
                dash: None,
            })
            .collect();
        let missing = vec![None; kinds.len()];
        let table = Arc::new(SegmentTable::new(fixed, &missing, Vec::new(), &[], cache));
        let net = Arc::new(Net {
            kinds,
            cached,
            requests: AtomicU32::new(0),
            table: Some(Arc::clone(&table)),
        });
        let inner = Arc::clone(&net) as Arc<dyn ReadAt>;
        (net, PassReader::new(inner, Some(table), Arc::default()))
    }

    /// Lit `len` octets à `offset`, comme la passe : le segment perdu, ou l'erreur qui l'arrête.
    fn read(r: &PassReader, offset: u64, len: u64) -> Result<Option<LostSegment>, IoError> {
        let mut buf = vec![0; usize::try_from(len).unwrap()];
        match r.read_at(offset, &mut buf) {
            Ok(_) => Ok(None),
            Err(e) => r.absorb(e, (offset, offset + len)).map(Some),
        }
    }

    fn kind(r: Result<Option<LostSegment>, IoError>) -> NetErrorKind {
        match r {
            Err(IoError::Net { kind, .. }) => kind,
            other => panic!("erreur du réseau attendue : {other:?}"),
        }
    }

    #[test]
    fn a_lost_segment_is_named_and_asked_once() {
        let gone = NetErrorKind::Status(404);
        let (net, r) = reader(vec![None, Some(gone.clone()), None]);
        assert_eq!(read(&r, 0, 50).unwrap(), None);
        // La lecture commence dans le segment sain qui précède.
        for at in [80, 100, 150] {
            let lost = read(&r, at, 30).unwrap().unwrap();
            assert_eq!((lost.index, lost.number), (1, 41));
            assert_eq!(lost.kind, gone);
        }
        assert_eq!(net.requests.load(Ordering::SeqCst), 1);
        assert_eq!(r.failure_start(80), Some(100));
        assert_eq!(read(&r, 200, 50).unwrap(), None);
        assert!(r.nothing_read().is_none() && r.fatal().is_none());
    }

    #[test]
    fn a_silent_server_stops_the_pass() {
        let down = || Some(NetErrorKind::Timeout);
        // Une réponse entre deux silences remet le compte à zéro.
        let (net, r) = reader(vec![down(), down(), None, down(), down(), down(), down()]);
        for at in [0, 100, 200, 300, 400] {
            assert!(read(&r, at, 10).is_ok(), "{at}");
        }
        assert_eq!(kind(read(&r, 500, 10)), NetErrorKind::Timeout);
        // Plus aucune requête.
        let asked = net.requests.load(Ordering::SeqCst);
        assert_eq!(kind(read(&r, 600, 10)), NetErrorKind::Timeout);
        assert_eq!(net.requests.load(Ordering::SeqCst), asked);
        assert!(r.fatal().is_some());
    }

    /// Un serveur qui refuse tout n'est pas parcouru jusqu'au bout.
    #[test]
    fn a_refusing_server_stops_the_pass() {
        let no = |s| Some(NetErrorKind::Status(s));
        let (net, r) = reader(vec![None, no(403), no(503), no(403), None, None]);
        for at in [0, 100, 200] {
            assert!(read(&r, at, 10).is_ok(), "{at}");
        }
        assert_eq!(kind(read(&r, 300, 10)), NetErrorKind::Status(403));
        assert_eq!(kind(read(&r, 400, 10)), NetErrorKind::Status(403));
        assert_eq!(net.requests.load(Ordering::SeqCst), 3);
    }

    /// Copie locale : les segments absents ou modifiés se passent un à un, sans arrêter la passe.
    #[test]
    fn a_local_copy_is_read_to_its_end() {
        for k in [
            NetErrorKind::NotCopied(ma_io::NotCopied::Pending),
            NetErrorKind::CopyAltered,
        ] {
            let mut kinds = vec![Some(k.clone()); 6];
            kinds.push(None);
            let (_, r) = reader(kinds);
            for i in 0..6 {
                assert_eq!(read(&r, i * SEG, 10).unwrap().unwrap().kind, k);
            }
            assert_eq!(read(&r, 600, 10).unwrap(), None);
            assert!(r.fatal().is_none() && r.nothing_read().is_none());
        }
    }

    /// Un segment resté en cache ne dit rien du serveur : le compte continue.
    #[test]
    fn a_cached_segment_does_not_reset_the_count() {
        let down = || Some(NetErrorKind::Unreachable);
        let kinds = || vec![None, down(), None, down(), None, down()];
        let run = |cached: Vec<u64>| {
            let (_, r) = reader_cached(kinds(), cached);
            for at in [0, 100, 200, 300, 400] {
                assert!(read(&r, at, 10).is_ok(), "{at}");
            }
            read(&r, 500, 10).is_ok()
        };
        assert!(!run(vec![2, 4]), "cache seul entre les échecs");
        assert!(run(vec![2]), "le serveur a rendu le segment 4");
    }

    #[test]
    fn refusals_and_cancellation_are_never_absorbed() {
        for k in [
            NetErrorKind::Cancelled,
            NetErrorKind::Certificate,
            NetErrorKind::Refused,
        ] {
            let (_, r) = reader(vec![Some(k.clone()), None]);
            assert_eq!(kind(read(&r, 0, 10)), k);
            assert_eq!(kind(read(&r, 100, 10)), k);
        }
    }

    #[test]
    fn nothing_read_keeps_the_cause() {
        let denied = NetErrorKind::Status(403);
        let (_, r) = reader(vec![Some(denied.clone()); 2]);
        for i in 0..2 {
            assert!(read(&r, i * SEG, 10).unwrap().is_some());
        }
        assert!(matches!(r.nothing_read(), Some(IoError::Net { kind, .. }) if kind == denied));
    }

    #[test]
    fn a_single_resource_absorbs_nothing() {
        let net = Net {
            kinds: vec![Some(NetErrorKind::Status(404))],
            cached: Vec::new(),
            requests: AtomicU32::new(0),
            table: None,
        };
        let r = PassReader::new(Arc::new(net), None, Arc::default());
        assert_eq!(kind(read(&r, 0, 10)), NetErrorKind::Status(404));
    }
}
