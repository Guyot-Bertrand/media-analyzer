//! Lecture séquentielle des paquets (par blocs de 4 Mio), resynchronisation et ouverture d'un
//! fichier (`probe`).

use std::path::Path;

use ma_core::{Family, Message, MessageSink, Param, Severity};
use ma_io::{FileSource, HeadError, IoError, PROBE_BYTES, ReadAt, Source, read_head};

use crate::messages::{ADAPTATION_LENGTH, RESYNC, TRUNCATED_PACKET};
use crate::packet::{
    Packet, PacketFormat, PacketHeader, SYNC_BYTE, SYNC_RUN, TS_PACKET_SIZE, detect_format,
    parse_header, parse_packet,
};

/// Taille des blocs lus par le scanner.
const BLOCK: usize = 4 << 20;
/// Plus petit bloc accepté par `with_block` : la recherche de synchronisation doit tenir dedans.
const MIN_BLOCK: usize = 16 << 10;
/// Invariant interne rompu (ne doit pas arriver) : erreur explicite, jamais de panique.
const INCONSISTENT: IoError = IoError::InvalidData("ts-scanner-inconsistent");
const SUB_FAMILY: &str = "sync";

/// Paquet lu, avec sa position dans le fichier.
#[derive(Debug)]
pub struct ScannedPacket<'a> {
    /// Offset de l'octet 0x47 (pour `Tts192`, le préfixe horodaté le précède de 4 octets).
    pub offset: u64,
    /// Numéro du paquet depuis le début de la plage : rang de son créneau sur la grille. Chaque
    /// créneau consomme un numéro, y compris un créneau à octet de synchro faux
    /// ([`ScanEvent::BadSync`]) et un paquet à champ d'adaptation invalide
    /// ([`ScanEvent::BadAdaptation`]) ; les octets parasites hors grille
    /// ([`ScanEvent::Resync`]) n'en consomment pas.
    pub index: u64,
    pub packet: Packet<'a>,
}

/// Événement du scanner : un créneau de la grille des paquets, ou une reprise hors grille.
#[derive(Debug)]
pub enum ScanEvent<'a> {
    Packet(ScannedPacket<'a>),
    /// Créneau de la grille sauté par la resynchronisation ; sauté par l'indexation. Son octet de
    /// synchro (`raw[0]`) n'est pas 0x47 pour le premier créneau d'un saut ; les suivants du même
    /// saut peuvent porter 0x47 sans suite de synchros à la période derrière eux.
    BadSync {
        offset: u64,
        index: u64,
        raw: &'a [u8; TS_PACKET_SIZE],
    },
    /// Champ d'adaptation invalide ; sauté par l'indexation, en-tête lisible.
    BadAdaptation {
        offset: u64,
        index: u64,
        header: PacketHeader,
    },
    /// Octets parasites hors grille : la nouvelle grille commence à `resumed` ; `index` = numéro
    /// du créneau suivant.
    Resync {
        lost: u64,
        resumed: u64,
        index: u64,
    },
}

/// Événement calculé par `advance`, sans emprunt du tampon.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// Paquet valide : (offset, index, position dans le tampon).
    Packet(u64, u64, usize),
    BadSync(u64, u64, usize),
    BadAdaptation(u64, u64, PacketHeader),
    Resync(u64, u64, u64),
}

/// Lecteur séquentiel de paquets. `next` emprunte `self` (itérateur « prêteur ») : le paquet
/// pointe dans le tampon interne, sans copie.
pub struct PacketScanner<'s> {
    src: &'s dyn ReadAt,
    format: PacketFormat,
    /// Octet 0x47 attendu du prochain paquet.
    pos: u64,
    /// Fin exclusive des données exploitables.
    limit: u64,
    index: u64,
    /// Fin (exclusive) des créneaux sautés à rendre en `BadSync` : `pos` y avance d'une période
    /// à la fois.
    bad_until: u64,
    buf: Vec<u8>,
    buf_start: u64,
    /// La dernière lecture a rendu moins que demandé : rien de plus à attendre dans ce bloc.
    exhausted: bool,
    /// Taille des lectures.
    block: usize,
}

impl<'s> PacketScanner<'s> {
    /// `start` est l'offset de l'octet 0x47 du premier paquet (voir `detect_format`/`probe`) ;
    /// `end` borne la lecture (exclusif), `None` pour aller jusqu'à la fin de la source.
    #[must_use]
    pub fn new(src: &'s dyn ReadAt, format: PacketFormat, start: u64, end: Option<u64>) -> Self {
        let limit = end.map_or(src.len(), |e| e.min(src.len()));
        PacketScanner {
            src,
            format,
            pos: start,
            limit,
            index: 0,
            bad_until: 0,
            buf: Vec::new(),
            buf_start: 0,
            exhausted: false,
            block: BLOCK,
        }
    }

    /// Lit par blocs de `block` octets (bornés à [16 Kio, 4 Mio]) au lieu de 4 Mio.
    #[must_use]
    pub(crate) fn with_block(mut self, block: usize) -> Self {
        self.block = block.clamp(MIN_BLOCK, BLOCK);
        self
    }

    /// Reprend la lecture à `at` après des octets sautés (segment perdu d'une ressource
    /// segmentée) : 0x47 attendu à `at`, resynchronisation sinon, comme au départ. La
    /// numérotation des créneaux continue (les octets sautés n'en consomment pas).
    pub(crate) fn restart(&mut self, at: u64) {
        self.pos = at;
        self.bad_until = 0;
        self.buf.clear();
        self.buf_start = at;
        self.exhausted = false;
    }

    fn buf_end(&self) -> u64 {
        self.buf_start + self.buf.len() as u64
    }

    /// Charge un bloc à partir de `at`.
    fn load(&mut self, at: u64) -> Result<(), IoError> {
        let block = self.block;
        let want = usize::try_from(self.limit.saturating_sub(at)).map_or(block, |n| n.min(block));
        self.buf.clear();
        self.buf.resize(want, 0);
        self.buf_start = at;
        let got = self.src.read_at(at, &mut self.buf)?;
        self.buf.truncate(got);
        self.exhausted = got < want || at + want as u64 >= self.limit;
        Ok(())
    }

    /// Garantit que `[at, at + need)` est en mémoire, sauf si la source s'arrête avant.
    fn ensure(&mut self, at: u64, need: usize) -> Result<(), IoError> {
        let covered = at >= self.buf_start && at + need as u64 <= self.buf_end();
        if covered || (self.exhausted && at >= self.buf_start) {
            return Ok(());
        }
        self.load(at)
    }

    /// Octets disponibles à partir de `at` (après `ensure`).
    fn available(&self, at: u64) -> usize {
        usize::try_from(self.buf_end().saturating_sub(at)).unwrap_or(usize::MAX)
    }

    /// Fin (exclusive) des données connues : celle du dernier bloc s'il est court (données
    /// illisibles au-delà : segment perdu d'une ressource segmentée, fichier tronqué), sinon
    /// `limit`.
    fn data_end(&self) -> u64 {
        if self.exhausted {
            self.buf_end().min(self.limit)
        } else {
            self.limit
        }
    }

    fn byte(&self, at: u64) -> Option<u8> {
        let i = usize::try_from(at.checked_sub(self.buf_start)?).ok()?;
        self.buf.get(i).copied()
    }

    /// Premier offset `>= from` où `SYNC_RUN` synchronisations consécutives tombent à la période
    /// (moins si les données s'arrêtent avant).
    fn find_sync(&mut self, from: u64) -> Result<Option<u64>, IoError> {
        let period = self.format.size() as u64;
        let span = (SYNC_RUN as u64 - 1) * period + 1;
        let mut q = from;
        while q < self.limit {
            self.ensure(
                q,
                usize::try_from(span).unwrap_or(usize::MAX).min(self.block),
            )?;
            // Dernier candidat dont toute la fenêtre est en mémoire (ou jusqu'à la fin des données).
            let end = if self.exhausted {
                self.buf_end()
            } else {
                (self.buf_end() + 1).saturating_sub(span).max(q + 1)
            };
            let data_end = self.data_end();
            while q < end {
                if self.byte(q) == Some(SYNC_BYTE)
                    && (1..SYNC_RUN as u64).all(|k| {
                        let at = q + k * period;
                        at >= data_end || self.byte(at) == Some(SYNC_BYTE)
                    })
                {
                    return Ok(Some(q));
                }
                q += 1;
            }
            if self.exhausted {
                break;
            }
        }
        Ok(None)
    }

    /// Fenêtre de 188 octets à la position `i` du tampon.
    fn raw(&self, i: usize) -> Result<&[u8; TS_PACKET_SIZE], IoError> {
        self.buf
            .get(i..i + TS_PACKET_SIZE)
            .and_then(|w| <&[u8; TS_PACKET_SIZE]>::try_from(w).ok())
            .ok_or(INCONSISTENT)
    }

    /// Créneau sauté suivant (`pos < bad_until`) : ses octets sont relus, la recherche de
    /// synchro a pu recharger le tampon au-delà.
    fn bad_slot(&mut self) -> Result<Step, IoError> {
        let offset = self.pos;
        let index = self.index;
        self.ensure(offset, TS_PACKET_SIZE)?;
        let i = usize::try_from(offset.checked_sub(self.buf_start).ok_or(INCONSISTENT)?)
            .map_err(|_| INCONSISTENT)?;
        self.raw(i)?;
        self.pos += self.format.size() as u64;
        self.index += 1;
        Ok(Step::BadSync(offset, index, i))
    }

    /// Prochain événement, sans emprunt du tampon.
    fn advance(&mut self, sink: &mut dyn MessageSink) -> Result<Option<Step>, IoError> {
        let tail = self.format.tail();
        let period = self.format.size();
        if self.pos < self.bad_until {
            return self.bad_slot().map(Some);
        }
        if self.pos >= self.limit {
            return Ok(None);
        }
        let follows = self.pos + (period as u64) < self.limit;
        self.ensure(self.pos, if follows { period + 1 } else { tail })?;
        // Fin des données lisibles : elle tient lieu de fin de la ressource pour la recherche de
        // synchro (rien n'est sauté ni demandé au-delà : la lecture y reprend peut-être).
        let mut end = self.data_end();
        let follows = self.pos + (period as u64) < end;
        let avail = self
            .available(self.pos)
            .min(usize::try_from(self.limit - self.pos).unwrap_or(usize::MAX));
        if avail == 0 {
            self.pos = self.limit;
            return Ok(None);
        }
        let mut resumed = None;
        if self.byte(self.pos) != Some(SYNC_BYTE) {
            let found = self.find_sync(self.pos + 1)?;
            end = self.data_end();
            resumed = Some(found.unwrap_or(end));
        } else if follows && self.byte(self.pos + period as u64) != Some(SYNC_BYTE) {
            // Candidat suspect : le paquet suivant n'est pas à la période. Une vraie suite de
            // synchros qui commence avant lui prouve qu'il est faux (0x47 parasite) ; sinon
            // c'est le dernier paquet avant une zone parasite. La reprise doit être prouvée : une
            // synchro réelle à la période après elle, ou un paquet entier qui finit exactement à
            // la fin des données. Sinon (la fin des données tombe au milieu de son paquet), elle
            // ne prouve rien : un 0x47 dans la fin du dernier paquet ne le fait pas perdre.
            // Ambiguïté restante : un 0x47 du dernier paquet placé exactement à la longueur du
            // fragment final (paquet « repris » finissant pile à la fin) ne peut pas être
            // distingué d'un vrai paquet précédé d'octets parasites ; la reprise est retenue.
            let lost = self.pos;
            let found = self.find_sync(lost + 1)?;
            end = self.data_end();
            resumed = found.filter(|&q| {
                q < lost + period as u64 && (q + (period as u64) < end || q + tail as u64 == end)
            });
            self.ensure(lost, tail)?;
        }
        if let Some(resumed) = resumed {
            let lost = self.pos;
            sink.push(
                Message::new(&RESYNC, Severity::Warning, Family::Transport, SUB_FAMILY)
                    .param("skipped", Param::UInt(resumed - lost))
                    .at(lost),
            );
            // Sans reprise, la fin des données tient lieu de créneau suivant.
            let next_slot = if resumed == end {
                resumed + self.format.sync_offset() as u64
            } else {
                resumed
            };
            if (next_slot - lost).is_multiple_of(period as u64) {
                // La grille continue : chaque créneau sauté est rendu et garde son numéro.
                self.bad_until = next_slot;
                return self.bad_slot().map(Some);
            }
            self.pos = resumed;
            return Ok(Some(Step::Resync(lost, resumed, self.index)));
        }
        if avail < tail {
            sink.push(
                Message::new(
                    &TRUNCATED_PACKET,
                    Severity::Warning,
                    Family::Transport,
                    SUB_FAMILY,
                )
                .param("bytes", Param::UInt(avail as u64))
                .at(self.pos),
            );
            self.pos = self.limit;
            return Ok(None);
        }
        let offset = self.pos;
        let index = self.index;
        self.pos += period as u64;
        self.index += 1;
        let i = usize::try_from(offset - self.buf_start).map_err(|_| INCONSISTENT)?;
        let raw = self.raw(i)?;
        if parse_packet(raw).is_ok() {
            return Ok(Some(Step::Packet(offset, index, i)));
        }
        let header = parse_header(raw);
        sink.push(
            Message::new(
                &ADAPTATION_LENGTH,
                Severity::Warning,
                Family::Transport,
                SUB_FAMILY,
            )
            .param("length", Param::UInt(u64::from(raw[4])))
            .at(offset)
            .pid(header.pid),
        );
        Ok(Some(Step::BadAdaptation(offset, index, header)))
    }

    /// Événement suivant, `None` à la fin des données : chaque créneau de la grille (paquet,
    /// créneau à octet de synchro faux, paquet à champ d'adaptation invalide) et chaque reprise
    /// hors grille, dans l'ordre du fichier. Les octets sautés produisent `ts-resync` (un message
    /// par saut, qu'il donne des `BadSync` ou un `Resync`), un dernier paquet incomplet
    /// `ts-truncated-packet`, un champ d'adaptation invalide `ts-adaptation-length`.
    ///
    /// # Errors
    /// Une source tronquée ou modifiée renvoie l'erreur d'E/S.
    pub fn next_event(
        &mut self,
        sink: &mut dyn MessageSink,
    ) -> Result<Option<ScanEvent<'_>>, IoError> {
        let Some(step) = self.advance(sink)? else {
            return Ok(None);
        };
        self.event(step).map(Some)
    }

    /// Événement emprunté au tampon pour `step`.
    fn event(&self, step: Step) -> Result<ScanEvent<'_>, IoError> {
        Ok(match step {
            Step::Packet(offset, index, i) => {
                // Déjà validé par `advance` : un échec ici serait un défaut interne, signalé et
                // non masqué.
                let packet = parse_packet(self.raw(i)?).map_err(|_| INCONSISTENT)?;
                ScanEvent::Packet(ScannedPacket {
                    offset,
                    index,
                    packet,
                })
            }
            Step::BadSync(offset, index, i) => ScanEvent::BadSync {
                offset,
                index,
                raw: self.raw(i)?,
            },
            Step::BadAdaptation(offset, index, header) => ScanEvent::BadAdaptation {
                offset,
                index,
                header,
            },
            Step::Resync(lost, resumed, index) => ScanEvent::Resync {
                lost,
                resumed,
                index,
            },
        })
    }

    /// Paquet suivant (`next_event` restreint aux paquets valides), `None` à la fin des données.
    /// Les créneaux à octet de synchro faux et les paquets à champ d'adaptation invalide sont
    /// sautés, avec leurs numéros. Messages : voir [`PacketScanner::next_event`].
    ///
    /// # Errors
    /// Une source tronquée ou modifiée renvoie l'erreur d'E/S.
    pub fn next(
        &mut self,
        sink: &mut dyn MessageSink,
    ) -> Result<Option<ScannedPacket<'_>>, IoError> {
        loop {
            // Créneaux sautés restants : `next` ne les rend pas, inutile de les relire.
            if self.pos < self.bad_until {
                let period = self.format.size() as u64;
                let slots = (self.bad_until - self.pos).div_ceil(period);
                self.index += slots;
                self.pos += slots * period;
            }
            match self.advance(sink)? {
                None => return Ok(None),
                Some(step @ Step::Packet(..)) => {
                    let ScanEvent::Packet(p) = self.event(step)? else {
                        return Err(INCONSISTENT);
                    };
                    return Ok(Some(p));
                }
                Some(_) => {}
            }
        }
    }
}

/// Échec d'ouverture d'un fichier.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("fichier vide")]
    Empty,
    #[error("accès au fichier refusé")]
    AccessDenied,
    #[error("format non reconnu : ce n'est pas un flux de transport MPEG-2")]
    NotTs,
    /// Déclaré pour l'ouverture complète : n'est produit qu'à partir de la source d'AU (Tâche 11),
    /// quand le fichier ne contient aucun flux vidéo.
    #[error("aucun flux vidéo")]
    NoVideo,
    #[error(transparent)]
    Io(#[from] IoError),
    /// Base de travail indisponible (dossier de travail, création, suppression pendant
    /// l'ouverture).
    #[error(transparent)]
    Store(#[from] ma_store::StoreError),
}

impl From<HeadError> for OpenError {
    fn from(e: HeadError) -> OpenError {
        match e {
            HeadError::Empty => OpenError::Empty,
            HeadError::AccessDenied => OpenError::AccessDenied,
            HeadError::NotFound => OpenError::Io(IoError::Os(std::io::ErrorKind::NotFound.into())),
            HeadError::Io(e) => OpenError::Io(e),
        }
    }
}

/// Classe l'erreur d'ouverture de `path` comme [`HeadError`], sauf l'absence du fichier, rendue
/// telle quelle en [`OpenError::Io`] : la conversion de [`HeadError::NotFound`] (sans
/// `io::Error`) perdrait le code et le message du système.
fn open_error(e: IoError) -> OpenError {
    match e {
        IoError::Os(ref os) if os.kind() == std::io::ErrorKind::NotFound => OpenError::Io(e),
        other => HeadError::from(other).into(),
    }
}

/// Ouvre `path` et détecte le format dans sa tête ([`probe_source`] sur le fichier). Renvoie la
/// source (`Source::File`), le format et l'offset du premier octet 0x47.
///
/// # Errors
/// `AccessDenied` (lecture refusée), `Empty`, `NotTs`, `Io`.
pub fn probe(path: &Path) -> Result<(Source, PacketFormat, u64), OpenError> {
    probe_source(Source::File(FileSource::open(path).map_err(open_error)?))
}

/// Détecte le format dans la tête de `file`, ressource déjà ouverte (fichier, HTTP, segmentée) :
/// tête de `ma_io::PROBE_BYTES` au plus, lue par `ma_io::read_head`, seule règle de lecture de
/// tête du moteur, partagée avec le registre de `ma-open`. Renvoie la source, le format et
/// l'offset du premier octet 0x47.
///
/// # Errors
/// `AccessDenied` (lecture refusée), `Empty`, `NotTs`, `Io`.
pub fn probe_source(file: Source) -> Result<(Source, PacketFormat, u64), OpenError> {
    let head = read_head(&file, PROBE_BYTES)?;
    let (format, offset) = detect_format(&head).ok_or(OpenError::NotTs)?;
    Ok((file, format, offset as u64))
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]
mod tests {
    use super::*;
    use crate::messages::{ADAPTATION_LENGTH, RESYNC, TRUNCATED_PACKET};
    use crate::testutil::{packet, repacketize};
    use ma_core::{Param, VecSink};
    use ma_io::testing::MemSource;
    use proptest::prelude::*;

    fn stream(n: usize) -> Vec<u8> {
        (0..n)
            .flat_map(|i| packet(0x100, i == 0, (i % 16) as u8, None, &[i as u8; 10]))
            .collect()
    }

    /// Parcourt tout et renvoie (offset, index, pid, cc) de chaque paquet.
    fn scan_all(
        src: &dyn ReadAt,
        f: PacketFormat,
        start: u64,
        end: Option<u64>,
        sink: &mut VecSink,
    ) -> Vec<(u64, u64, u16, u8)> {
        let mut sc = PacketScanner::new(src, f, start, end);
        let mut out = Vec::new();
        while let Some(p) = sc.next(sink).unwrap() {
            out.push((p.offset, p.index, p.packet.header.pid, p.packet.header.cc));
        }
        out
    }

    #[test]
    fn scans_every_format_with_exact_offsets() {
        let ts = stream(30);
        for f in [
            PacketFormat::Ts188,
            PacketFormat::Tts192,
            PacketFormat::Rs204,
            PacketFormat::Ts208,
        ] {
            let data = repacketize(&ts, f);
            let (_, off) = detect_format(&data).unwrap();
            let mut sink = VecSink::default();
            let got = scan_all(&MemSource::new(data), f, off as u64, None, &mut sink);
            assert_eq!(got.len(), 30, "{f:?}");
            for (i, g) in got.iter().enumerate() {
                assert_eq!(g.0, (f.sync_offset() + i * f.size()) as u64);
                assert_eq!(g.1, i as u64);
            }
            assert!(sink.messages.is_empty());
        }
    }

    #[test]
    fn range_start_and_end_are_honoured() {
        let src = MemSource::new(stream(30));
        let mut sink = VecSink::default();
        let got = scan_all(&src, PacketFormat::Ts188, 188 * 5, Some(188 * 9), &mut sink);
        assert_eq!(
            got.iter().map(|g| g.0).collect::<Vec<_>>(),
            vec![940, 1128, 1316, 1504]
        );
        assert_eq!(got[0].1, 0, "l'index compte depuis `start`");
        // Plage vide ou hors fichier.
        assert!(scan_all(&src, PacketFormat::Ts188, 10_000_000, None, &mut sink).is_empty());
        assert!(scan_all(&src, PacketFormat::Ts188, 400, Some(100), &mut sink).is_empty());
        assert!(sink.messages.is_empty());
    }

    #[test]
    fn resync_after_garbage_keeps_offsets() {
        let mut data = vec![0xAAu8; 1000];
        data.extend(stream(10));
        data.extend([0x11u8; 7]);
        data.extend(stream(10));
        let (f, off) = detect_format(&data).unwrap();
        assert_eq!((f, off), (PacketFormat::Ts188, 1000));
        let mut sink = VecSink::default();
        let got = scan_all(&MemSource::new(data), f, off as u64, None, &mut sink);
        assert_eq!(got.len(), 20);
        for (i, g) in got.iter().enumerate() {
            let extra = if i < 10 { 0 } else { 7 };
            assert_eq!(g.0, 1000 + extra + i as u64 * 188, "paquet {i}");
            assert_eq!(g.1, i as u64);
        }
        let resyncs: Vec<_> = sink.messages.iter().filter(|m| m.id == RESYNC.id).collect();
        assert_eq!(sink.messages.len(), 1);
        assert_eq!(resyncs[0].params, vec![("skipped", Param::UInt(7))]);
        assert_eq!(resyncs[0].offset, Some(1000 + 10 * 188));
    }

    #[test]
    fn false_sync_byte_in_garbage_is_not_trusted() {
        let mut data = stream(6);
        data.extend([0x00, 0x47, 0x47, 0x47]); // 0x47 isolés
        data.extend(stream(6));
        let mut sink = VecSink::default();
        let got = scan_all(
            &MemSource::new(data),
            PacketFormat::Ts188,
            0,
            None,
            &mut sink,
        );
        assert_eq!(got.len(), 12);
        assert_eq!(got[6].0, 6 * 188 + 4);
        assert_eq!(sink.messages.len(), 1);
    }

    #[test]
    fn false_sync_byte_at_range_start_is_not_trusted() {
        let mut data = vec![0x47, 0x00, 0x47];
        data.extend(stream(8));
        let mut sink = VecSink::default();
        let got = scan_all(
            &MemSource::new(data),
            PacketFormat::Ts188,
            0,
            None,
            &mut sink,
        );
        assert_eq!(got.len(), 8);
        assert_eq!(got[0].0, 3);
        assert_eq!(sink.messages[0].params, vec![("skipped", Param::UInt(3))]);
    }

    #[test]
    fn garbage_without_any_packet_after_it_ends_the_scan() {
        let mut data = stream(3);
        data.extend([0x00u8; 500]);
        let mut sink = VecSink::default();
        let got = scan_all(
            &MemSource::new(data),
            PacketFormat::Ts188,
            0,
            None,
            &mut sink,
        );
        assert_eq!(got.len(), 3);
        assert_eq!(sink.messages.len(), 1);
        assert_eq!(sink.messages[0].params, vec![("skipped", Param::UInt(500))]);
    }

    /// Octets parasites commençant par un 0x47 (au créneau de synchro), puis un seul vrai paquet
    /// qui finit exactement à la fin des données : la reprise sur ce paquet est acceptée.
    #[test]
    fn garbage_before_a_last_packet_ending_the_data_is_one_resync() {
        for f in [
            PacketFormat::Ts188,
            PacketFormat::Tts192,
            PacketFormat::Rs204,
        ] {
            let all = repacketize(&stream(11), f);
            let mut junk = [0x01u8, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07];
            junk[f.sync_offset()] = SYNC_BYTE;
            let mut data = all[..10 * f.size()].to_vec();
            data.extend(junk);
            data.extend(&all[10 * f.size()..]);
            let mut sink = VecSink::default();
            let got = scan_all(
                &MemSource::new(data),
                f,
                f.sync_offset() as u64,
                None,
                &mut sink,
            );
            let last = (f.sync_offset() + 10 * f.size() + 7) as u64;
            assert_eq!(got.len(), 11, "{f:?}");
            assert_eq!(got[10].0, last, "{f:?}");
            let msgs: Vec<_> = sink.messages.iter().map(|m| (m.id, m.offset)).collect();
            assert_eq!(
                msgs,
                vec![(RESYNC.id, Some((f.sync_offset() + 10 * f.size()) as u64))],
                "{f:?}"
            );
            assert_eq!(sink.messages[0].params, vec![("skipped", Param::UInt(7))]);
        }
    }

    /// Fragment final sans 0x47 après un dernier paquet qui porte un 0x47 dans sa charge : le
    /// 0x47 n'a aucune synchro à la période après lui (fin des données), il ne prouve pas que
    /// le paquet est faux.
    #[test]
    fn sync_byte_near_the_end_of_the_last_packet_is_not_a_resync() {
        let mut data = stream(5);
        data[4 * 188 + 180] = SYNC_BYTE;
        data.extend([0x00u8; 50]);
        let mut sink = VecSink::default();
        let got = scan_all(
            &MemSource::new(data),
            PacketFormat::Ts188,
            0,
            None,
            &mut sink,
        );
        assert_eq!(got.len(), 5, "dernier paquet perdu");
        let msgs: Vec<_> = sink.messages.iter().map(|m| (m.id, m.offset)).collect();
        assert_eq!(msgs, vec![(RESYNC.id, Some(5 * 188))]);
        assert_eq!(sink.messages[0].params, vec![("skipped", Param::UInt(50))]);
    }

    #[test]
    fn resync_across_block_boundary() {
        // Plus de 4 Mio : le bruit se trouve à cheval sur la frontière de bloc.
        let per_block = BLOCK / 188;
        let mut data = stream(per_block - 1);
        data.extend(vec![0u8; 100]);
        data.extend(stream(40));
        let total = per_block - 1 + 40;
        let mut sink = VecSink::default();
        let got = scan_all(
            &MemSource::new(data),
            PacketFormat::Ts188,
            0,
            None,
            &mut sink,
        );
        assert_eq!(got.len(), total);
        assert_eq!(got[total - 1].0, ((total - 1) * 188 + 100) as u64);
        assert_eq!(sink.messages.len(), 1);
        assert_eq!(sink.messages[0].params, vec![("skipped", Param::UInt(100))]);
    }

    #[test]
    fn last_partial_packet_is_reported() {
        let data = stream(5);
        let src = MemSource::new(data[..188 * 4 + 60].to_vec());
        let mut sink = VecSink::default();
        let got = scan_all(&src, PacketFormat::Ts188, 0, None, &mut sink);
        assert_eq!(got.len(), 4);
        assert_eq!(sink.messages.len(), 1);
        let m = &sink.messages[0];
        assert_eq!(m.id, TRUNCATED_PACKET.id);
        assert_eq!(m.params, vec![("bytes", Param::UInt(60))]);
        assert_eq!(m.offset, Some(188 * 4));
        // Un 204 dont le trailer est coupé est incomplet aussi.
        let d = repacketize(&data, PacketFormat::Rs204);
        let mut sink = VecSink::default();
        let got = scan_all(
            &MemSource::new(d[..204 * 4 + 190].to_vec()),
            PacketFormat::Rs204,
            0,
            None,
            &mut sink,
        );
        assert_eq!(got.len(), 4);
        assert_eq!(sink.messages[0].params, vec![("bytes", Param::UInt(190))]);
    }

    #[test]
    fn truncated_source_ends_the_scan_without_panic() {
        use std::sync::atomic::{AtomicU64, Ordering};

        /// Comme `FileSource` : une lecture au-delà de la taille actuelle est `Truncated`.
        struct Shrinking {
            inner: MemSource,
            cut: AtomicU64,
        }
        impl ReadAt for Shrinking {
            fn len(&self) -> u64 {
                self.inner.len()
            }
            fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
                let cut = self.cut.load(Ordering::SeqCst);
                if offset + buf.len() as u64 > cut {
                    return Err(IoError::Truncated {
                        expected_len: self.inner.len(),
                        actual_len: cut,
                    });
                }
                self.inner.read_at(offset, buf)
            }
        }

        let packets = 2 * BLOCK / 188;
        let src = Shrinking {
            inner: MemSource::new(stream(packets)),
            cut: AtomicU64::new(u64::MAX),
        };
        let mut sink = VecSink::default();
        let mut sc = PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
        // Le 1er bloc contient BLOCK / 188 paquets entiers ; le fichier rétrécit ensuite.
        let in_first_block = BLOCK / 188;
        for i in 0..in_first_block {
            assert_eq!(sc.next(&mut sink).unwrap().unwrap().index, i as u64);
            if i == 0 {
                src.cut.store(1000, Ordering::SeqCst);
            }
        }
        let err = sc.next(&mut sink).err();
        assert!(
            matches!(
                err,
                Some(IoError::Truncated {
                    actual_len: 1000,
                    ..
                })
            ),
            "{err:?}"
        );
        assert!(sink.messages.is_empty());
    }

    #[test]
    fn stray_sync_byte_after_a_packet_is_not_a_packet() {
        let mut data = stream(10);
        data.extend([0x47, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06]);
        data.extend(stream(10));
        let mut sink = VecSink::default();
        let got = scan_all(
            &MemSource::new(data),
            PacketFormat::Ts188,
            0,
            None,
            &mut sink,
        );
        assert_eq!(got.len(), 20);
        for (i, g) in got.iter().enumerate() {
            let extra = if i < 10 { 0 } else { 7 };
            assert_eq!(g.0, extra + i as u64 * 188, "paquet {i}");
            assert_eq!(g.1, i as u64);
        }
        assert_eq!(sink.messages.len(), 1);
        assert_eq!(sink.messages[0].id, RESYNC.id);
        assert_eq!(sink.messages[0].params, vec![("skipped", Param::UInt(7))]);
    }

    #[test]
    fn bad_adaptation_length_is_reported_and_packet_skipped() {
        let mut data = stream(3);
        data[188 + 3] = 0x30;
        data[188 + 4] = 200;
        let mut sink = VecSink::default();
        let got = scan_all(
            &MemSource::new(data),
            PacketFormat::Ts188,
            0,
            None,
            &mut sink,
        );
        assert_eq!(got.iter().map(|g| g.1).collect::<Vec<_>>(), vec![0, 2]);
        assert_eq!(sink.messages.len(), 1);
        let m = &sink.messages[0];
        assert_eq!((m.id, m.offset), (ADAPTATION_LENGTH.id, Some(188)));
        assert_eq!(m.params, vec![("length", Param::UInt(200))]);
        assert_eq!(m.pid, Some(0x100));
    }

    #[test]
    fn bad_sync_slots_keep_packet_numbers() {
        let mut data = stream(2000);
        data[500 * 188] = 0x46;
        // Le créneau 500 garde ses octets bruts (relus après la recherche de synchro).
        data[500 * 188 + 1] = 0x01;
        data[500 * 188 + 2] = 0x23;
        for k in 1000..=1002 {
            data[k * 188] = 0x00;
        }
        let src = MemSource::new(data.clone());
        let mut sink = VecSink::default();
        let mut sc = PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
        let mut n = 0usize;
        while let Some(ev) = sc.next_event(&mut sink).unwrap() {
            let at = n as u64 * 188;
            match ev {
                ScanEvent::Packet(p) => {
                    assert!(n != 500 && !(1000..=1002).contains(&n), "créneau {n}");
                    assert_eq!((p.index, p.offset), (n as u64, at));
                }
                ScanEvent::BadSync { offset, index, raw } => {
                    assert!(n == 500 || (1000..=1002).contains(&n), "créneau {n}");
                    assert_eq!((index, offset), (n as u64, at));
                    assert_eq!(&raw[..], &data[n * 188..(n + 1) * 188]);
                }
                other => panic!("créneau {n} : {other:?}"),
            }
            n += 1;
        }
        assert_eq!(n, 2000);
        // `ts-resync` émis comme avant (un par saut).
        assert_eq!(sink.messages.len(), 2);
        assert!(sink.messages.iter().all(|m| m.id == RESYNC.id));
        assert_eq!(
            sink.messages[1].params,
            vec![("skipped", Param::UInt(3 * 188))]
        );
        assert_eq!(sink.messages[1].offset, Some(1000 * 188));
        // `next` rend tous les autres paquets, avec les mêmes numéros.
        let mut sink2 = VecSink::default();
        let got = scan_all(&src, PacketFormat::Ts188, 0, None, &mut sink2);
        let want: Vec<u64> = (0..2000u64)
            .filter(|i| *i != 500 && !(1000..=1002).contains(i))
            .collect();
        assert_eq!(got.iter().map(|g| g.1).collect::<Vec<_>>(), want);
        assert!(got.iter().all(|g| g.0 == g.1 * 188));
        assert_eq!(sink2.messages, sink.messages);
    }

    #[test]
    fn garbage_off_grid_is_one_resync() {
        let mut data = stream(11);
        data.extend([0x5Au8; 37]);
        data.extend(stream(20));
        let mut sink = VecSink::default();
        let src = MemSource::new(data);
        let mut sc = PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
        for i in 0..11 {
            match sc.next_event(&mut sink).unwrap() {
                Some(ScanEvent::Packet(p)) => assert_eq!(p.index, i),
                other => panic!("paquet {i} attendu : {other:?}"),
            }
        }
        let lost = 11 * 188;
        match sc.next_event(&mut sink).unwrap() {
            Some(ScanEvent::Resync {
                lost: l,
                resumed,
                index,
            }) => assert_eq!((l, resumed, index), (lost, lost + 37, 11)),
            other => panic!("resynchronisation attendue : {other:?}"),
        }
        match sc.next_event(&mut sink).unwrap() {
            Some(ScanEvent::Packet(p)) => assert_eq!((p.index, p.offset), (11, lost + 37)),
            other => panic!("paquet 11 attendu : {other:?}"),
        }
        assert_eq!(sink.messages.len(), 1);
        assert_eq!(sink.messages[0].id, RESYNC.id);
        assert_eq!(sink.messages[0].params, vec![("skipped", Param::UInt(37))]);
    }

    #[test]
    fn bad_adaptation_is_reported_with_header() {
        let mut data = stream(3);
        data[188 + 3] = 0x35; // adaptation et charge utile, CC 5
        data[188 + 4] = 190;
        let mut sink = VecSink::default();
        let src = MemSource::new(data);
        let mut sc = PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
        let mut kinds = Vec::new();
        while let Some(ev) = sc.next_event(&mut sink).unwrap() {
            match ev {
                ScanEvent::BadAdaptation {
                    offset,
                    index,
                    header,
                } => {
                    assert_eq!((offset, index), (188, 1));
                    assert_eq!((header.pid, header.cc, header.afc), (0x100, 5, 3));
                    kinds.push('A');
                }
                ScanEvent::Packet(_) => kinds.push('P'),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(kinds, vec!['P', 'A', 'P']);
        assert_eq!(sink.messages.len(), 1);
        let m = &sink.messages[0];
        assert_eq!(
            (m.id, m.offset, m.pid),
            (ADAPTATION_LENGTH.id, Some(188), Some(0x100))
        );
        assert_eq!(m.params, vec![("length", Param::UInt(190))]);
    }

    #[test]
    fn bad_sync_slots_in_every_format_and_at_the_end() {
        let ts = stream(30);
        for f in [
            PacketFormat::Ts188,
            PacketFormat::Tts192,
            PacketFormat::Rs204,
            PacketFormat::Ts208,
        ] {
            let mut data = repacketize(&ts, f);
            let at = |k: usize| f.sync_offset() + k * f.size();
            data[at(7)] = 0;
            data[at(29)] = 0; // dernier créneau
            let src = MemSource::new(data.clone());
            let mut sink = VecSink::default();
            let mut sc = PacketScanner::new(&src, f, f.sync_offset() as u64, None);
            let mut seen = Vec::new();
            while let Some(ev) = sc.next_event(&mut sink).unwrap() {
                match ev {
                    ScanEvent::Packet(p) => seen.push(('P', p.index, p.offset)),
                    ScanEvent::BadSync { offset, index, raw } => {
                        let o = usize::try_from(offset).unwrap();
                        assert_eq!(&raw[..], &data[o..o + TS_PACKET_SIZE]);
                        seen.push(('S', index, offset));
                    }
                    other => panic!("{f:?} : {other:?}"),
                }
            }
            assert_eq!(seen.len(), 30, "{f:?}");
            for (k, s) in seen.iter().enumerate() {
                let kind = if k == 7 || k == 29 { 'S' } else { 'P' };
                assert_eq!(*s, (kind, k as u64, at(k) as u64), "{f:?} créneau {k}");
            }
        }
    }

    #[test]
    fn bad_sync_slots_across_block_boundary() {
        // Les créneaux faux chevauchent la frontière d'un petit bloc : leurs octets sont relus.
        let mut data = stream(400);
        let first = MIN_BLOCK / 188 - 1;
        for k in first..first + 3 {
            data[k * 188] = 0x00;
            data[k * 188 + 100] = k as u8;
        }
        let src = MemSource::new(data.clone());
        let mut sink = VecSink::default();
        let mut sc = PacketScanner::new(&src, PacketFormat::Ts188, 0, None).with_block(MIN_BLOCK);
        let mut n = 0u64;
        let mut bad = 0;
        while let Some(ev) = sc.next_event(&mut sink).unwrap() {
            match ev {
                ScanEvent::Packet(p) => assert_eq!((p.offset, p.index), (n * 188, n)),
                ScanEvent::BadSync { offset, index, raw } => {
                    assert_eq!((offset, index), (n * 188, n));
                    let o = usize::try_from(offset).unwrap();
                    assert_eq!(&raw[..], &data[o..o + 188]);
                    bad += 1;
                }
                other => panic!("{other:?}"),
            }
            n += 1;
        }
        assert_eq!((n, bad), (400, 3));
    }

    fn temp(data: &[u8]) -> tempfile::NamedTempFile {
        use std::io::Write;
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(data).unwrap();
        f.flush().unwrap();
        f
    }

    #[ma_trace::covers("STRUCT.OPEN.04")]
    #[test]
    fn empty_text_and_unreadable_files_are_reported() {
        let empty = temp(&[]);
        assert!(matches!(probe(empty.path()), Err(OpenError::Empty)));

        let text = temp(
            "Ceci n'est pas un flux de transport.\n"
                .repeat(500)
                .as_bytes(),
        );
        assert!(matches!(probe(text.path()), Err(OpenError::NotTs)));

        let missing = probe(Path::new("/nonexistent/ma-ts/x.ts"));
        assert!(matches!(missing, Err(OpenError::Io(_))));
        // L'erreur du système est gardée (code et message), pas seulement son genre.
        let Err(OpenError::Io(IoError::Os(os))) = missing else {
            panic!("erreur du système attendue");
        };
        assert_eq!(os.raw_os_error(), Some(2), "ENOENT : {os}");

        let ok = temp(&repacketize(&stream(20), PacketFormat::Rs204));
        let (src, f, off) = probe(ok.path()).unwrap();
        assert_eq!((f, off, src.len()), (PacketFormat::Rs204, 0, 20 * 204));

        // SAFETY-free : id utilisateur lu via /proc (pas de `unsafe`).
        let root = std::fs::read_to_string("/proc/self/status").is_ok_and(|s| {
            s.lines()
                .any(|l| l.starts_with("Uid:") && l.split_whitespace().nth(1) == Some("0"))
        });
        if root {
            eprintln!("exécuté en root : cas accès refusé non vérifiable");
        } else {
            use std::os::unix::fs::PermissionsExt;
            let locked = temp(&stream(10));
            std::fs::set_permissions(locked.path(), std::fs::Permissions::from_mode(0o000))
                .unwrap();
            assert!(matches!(probe(locked.path()), Err(OpenError::AccessDenied)));
        }
    }

    #[test]
    fn open_error_messages_are_not_empty() {
        for e in [
            OpenError::Empty,
            OpenError::AccessDenied,
            OpenError::NotTs,
            OpenError::NoVideo,
        ] {
            assert!(!e.to_string().is_empty());
        }
        assert!(!OpenError::Io(IoError::Modified).to_string().is_empty());
        assert!(
            !OpenError::Store(ma_store::StoreError::Discarded)
                .to_string()
                .is_empty()
        );
    }

    proptest! {
        #[ma_trace::covers("SYN.ROBUST.01")]
        #[test]
        fn scanner_never_panics(
            data in prop::collection::vec(prop_oneof![Just(0x47u8), any::<u8>()], 0..4000),
            fmt in 0usize..4,
            start in 0u64..5000,
            end in prop::option::of(0u64..5000),
        ) {
            let f = [PacketFormat::Ts188, PacketFormat::Tts192, PacketFormat::Rs204, PacketFormat::Ts208][fmt];
            let _ = detect_format(&data);
            let src = MemSource::new(data);
            let mut sink = VecSink::default();
            let mut sc = PacketScanner::new(&src, f, start, end);
            let mut last = None;
            loop {
                // Une erreur (`ts-scanner-inconsistent` sur une source en mémoire) est un défaut.
                let p = match sc.next(&mut sink) {
                    Ok(Some(p)) => p,
                    Ok(None) => break,
                    Err(e) => {
                        prop_assert!(false, "erreur du scanner : {:?}", e);
                        break;
                    }
                };
                // Les offsets progressent strictement.
                if let Some(l) = last { prop_assert!(p.offset > l); }
                last = Some(p.offset);
            }
        }

        #[ma_trace::covers("SYN.ROBUST.01")]
        #[test]
        fn scan_events_never_panic(
            random in prop::collection::vec(prop_oneof![Just(0x47u8), any::<u8>()], 0..4000),
            altered in prop::collection::vec((0usize..6000, any::<u8>()), 0..40),
            inserted in prop::collection::vec((0usize..6000, 1usize..400), 0..4),
            use_ts in any::<bool>(),
            fmt in 0usize..4,
            small_blocks in any::<bool>(),
        ) {
            let f = [PacketFormat::Ts188, PacketFormat::Tts192, PacketFormat::Rs204, PacketFormat::Ts208][fmt];
            let data = if use_ts {
                // TS valide altéré : octets changés, octets parasites insérés.
                let mut d = repacketize(&stream(60), f);
                for (at, v) in altered {
                    if let Some(b) = d.get_mut(at) { *b = v; }
                }
                for (at, n) in inserted {
                    let at = at.min(d.len());
                    let junk: Vec<u8> = std::iter::repeat_n(0x47u8, n % 3)
                        .chain(std::iter::repeat_n(0x11, n))
                        .collect();
                    d.splice(at..at, junk);
                }
                d
            } else {
                random
            };
            let start = detect_format(&data).map_or(0, |(_, o)| o as u64);
            let src = MemSource::new(data);
            let mut sink = VecSink::default();
            let mut sc = PacketScanner::new(&src, f, start, None);
            if small_blocks { sc = sc.with_block(MIN_BLOCK); }
            let mut next_index = 0u64;
            let mut last_offset: Option<u64> = None;
            loop {
                // Une erreur (`ts-scanner-inconsistent` sur une source en mémoire) est un défaut.
                let ev = match sc.next_event(&mut sink) {
                    Ok(Some(ev)) => ev,
                    Ok(None) => break,
                    Err(e) => {
                        prop_assert!(false, "erreur du scanner : {:?}", e);
                        break;
                    }
                };
                let (offset, index, slot) = match ev {
                    ScanEvent::Packet(p) => (p.offset, p.index, true),
                    ScanEvent::BadSync { offset, index, .. }
                    | ScanEvent::BadAdaptation { offset, index, .. } => (offset, index, true),
                    ScanEvent::Resync { lost, resumed, index } => {
                        prop_assert!(resumed > lost);
                        (lost, index, false)
                    }
                };
                // Les créneaux sont numérotés sans trou ; une resynchronisation porte le numéro
                // du créneau suivant.
                prop_assert_eq!(index, next_index);
                if slot { next_index += 1; }
                // Les offsets progressent strictement (créneaux) ou ne reculent pas (reprise).
                if let Some(l) = last_offset {
                    let advances = if slot { offset > l } else { offset >= l };
                    prop_assert!(advances, "offset {} après {}", offset, l);
                }
                last_offset = Some(offset);
            }
        }
    }
}
