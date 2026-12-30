//! Simulateur pour les tests : source d'unités d'accès (`FakeSource`), décodeur (`FakeDecoder`) et
//! fabrique (`FakeFactory`). Compilé pour les tests de la crate, ou avec la feature `fake` pour les
//! tests des autres crates.
//!
//! Les entrées sont en ordre de décodage. Les images B sont réordonnées : `pres_idx` suit l'ordre de
//! présentation, `pts = pres_idx × PTS_STEP` ; sauf pour une source en ordre de décodage
//! ([`FakeSource::decode_order`], comme un ES brut : `pres_idx = decode_idx`). Le contenu d'une AU est `decode_idx` sur 4 octets
//! petit-boutistes, de sorte qu'un décodeur factice sait quelle image il reçoit.
//!
//! Corruption : `with_corrupt` ne modifie pas les octets de l'AU (ils restent les 4 octets de
//! `decode_idx`). L'état est lisible par `is_corrupt(decode_idx)` et `corrupt_set()` ; la fabrique du
//! décodeur factice clone le jeu au moment de sa création et le consulte avec le `decode_idx` lu dans
//! l'AU.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::{
    AuReadError, AuSource, Codec, DecodeError, DecodeErrorKind, DecodeMode, Decoder,
    DecoderFactory, DecoderStats, FrameEntry, Leading, ModePref, PictureType, PixelLayout, Planes,
    PtsOrder, RapKind, Received, Rect, Size, Viewport,
};

/// Durée d'une image en unités de `pts`.
pub const PTS_STEP: i64 = 3600;

/// Image brute : (présentation, type, RAP, leading), en ordre de décodage.
type Raw = (u32, PictureType, RapKind, Leading);

#[derive(Debug, Clone)]
pub struct FakeSource {
    codec: Codec,
    entries: Vec<FrameEntry>,
    by_pres: Vec<u32>,
    corrupt: HashSet<u32>,
    order: PtsOrder,
    /// Changement de séquence : à partir de cette image (présentation), taille d'affichage.
    size_change: Option<(u32, Size)>,
    /// Changements de codec : 1re image (décodage) et codec, dans l'ordre.
    codec_changes: Vec<(u32, Codec)>,
}

/// Images d'une suite `count` images après `start` (en présentation), `bframes` B par ancre P.
fn run(out: &mut Vec<Raw>, start: u32, count: u32, bframes: u32) {
    let (mut cur, mut left) = (start, count);
    while left > 0 {
        let group = (bframes + 1).min(left);
        let anchor = cur + group;
        out.push((anchor, PictureType::P, RapKind::None, Leading::None));
        for pres in cur + 1..anchor {
            out.push((pres, PictureType::B, RapKind::None, Leading::None));
        }
        cur = anchor;
        left -= group;
    }
}

fn closed_raw(gops: u32, gop_len: u32, bframes: u32, offset: u32) -> Vec<Raw> {
    assert!(gop_len >= 1, "gop_len doit valoir au moins 1");
    let mut raw = Vec::new();
    for g in 0..gops {
        let base = offset + g * gop_len;
        raw.push((base, PictureType::I, RapKind::Idr, Leading::None));
        run(&mut raw, base, gop_len - 1, bframes);
    }
    raw
}

impl FakeSource {
    /// Construit une source à partir d'entrées en ordre de décodage.
    ///
    /// # Panics
    /// Si `decode_idx` ne vaut pas la position, ou si `pres_idx` n'est pas une permutation.
    #[must_use]
    pub fn from_entries(codec: Codec, entries: Vec<FrameEntry>) -> FakeSource {
        let mut by_pres = vec![u32::MAX; entries.len()];
        for (pos, e) in entries.iter().enumerate() {
            assert_eq!(e.decode_idx as usize, pos, "decode_idx != position");
            let slot = by_pres
                .get_mut(e.pres_idx as usize)
                .expect("pres_idx hors limites");
            assert_eq!(*slot, u32::MAX, "pres_idx en double");
            *slot = e.decode_idx;
        }
        FakeSource {
            codec,
            entries,
            by_pres,
            corrupt: HashSet::new(),
            order: PtsOrder::Presentation,
            size_change: None,
            codec_changes: Vec::new(),
        }
    }

    fn from_raw(codec: Codec, raw: Vec<Raw>) -> FakeSource {
        let entries = raw
            .into_iter()
            .zip(0u32..)
            .map(|((pres, picture, rap, leading), decode_idx)| FrameEntry {
                decode_idx,
                pres_idx: pres,
                pts: i64::from(pres) * PTS_STEP,
                picture,
                rap,
                leading,
                start_lost: false,
            })
            .collect();
        FakeSource::from_entries(codec, entries)
    }

    /// GOP fermés H.264 : chaque GOP commence par un IDR.
    #[must_use]
    pub fn closed_gops(gops: u32, gop_len: u32, bframes: u32) -> FakeSource {
        FakeSource::from_raw(Codec::H264, closed_raw(gops, gop_len, bframes, 0))
    }

    /// Comme [`Self::closed_gops`], mais en ordre de décodage, comme un ES brut sans
    /// horodatage : `pres_idx = decode_idx`, `pts = decode_idx × PTS_STEP` (clé interne),
    /// [`PtsOrder::Decode`]. Le décodeur factice sort alors les images par `pts` croissant, sauf
    /// si la fabrique impose l'ordre de présentation réel ([`FakeFactory::output_key`]).
    #[must_use]
    pub fn decode_order(gops: u32, gop_len: u32, bframes: u32) -> FakeSource {
        let raw = closed_raw(gops, gop_len, bframes, 0)
            .into_iter()
            .zip(0u32..)
            .map(|((_, picture, rap, leading), d)| (d, picture, rap, leading))
            .collect();
        FakeSource::from_raw(Codec::H264, raw).with_pts_order(PtsOrder::Decode)
    }

    /// Change l'ordre annoncé des PTS de l'index ([`AuSource::pts_order`]).
    #[must_use]
    pub fn with_pts_order(mut self, order: PtsOrder) -> FakeSource {
        self.order = order;
        self
    }

    /// GOP ouverts HEVC : chaque GOP commence par un CRA suivi de ses `bframes` images RASL
    /// (précédant le CRA en présentation). Le premier CRA ouvre le flux.
    ///
    /// # Panics
    /// Si `gop_len <= bframes`.
    #[must_use]
    pub fn open_gops(gops: u32, gop_len: u32, bframes: u32) -> FakeSource {
        assert!(gop_len > bframes, "gop_len doit dépasser bframes");
        let mut raw = Vec::new();
        for g in 0..gops {
            let cra = g * gop_len + bframes;
            raw.push((cra, PictureType::I, RapKind::Cra, Leading::None));
            for pres in cra - bframes..cra {
                raw.push((pres, PictureType::B, RapKind::None, Leading::Skippable));
            }
            run(&mut raw, cra, gop_len - bframes - 1, bframes);
        }
        FakeSource::from_raw(Codec::Hevc, raw)
    }

    /// Comme [`Self::open_gops`], mais tous les RAP après le premier sont des `Bla` : leurs images
    /// en tête (`Skippable`) dépendent d'images remplacées et ne sortent pas du décodeur.
    ///
    /// # Panics
    /// Si `gop_len <= bframes`.
    #[must_use]
    pub fn broken_link_gops(gops: u32, gop_len: u32, bframes: u32) -> FakeSource {
        let mut s = FakeSource::open_gops(gops, gop_len, bframes);
        let first = s.entries.iter().position(|e| e.rap == RapKind::Cra);
        for (i, e) in s.entries.iter_mut().enumerate() {
            if e.rap == RapKind::Cra && Some(i) != first {
                e.rap = RapKind::Bla;
            }
        }
        s
    }

    /// Transforme en RADL (décodable) l'image qui précède immédiatement chaque CRA en présentation.
    #[must_use]
    pub fn with_radl(mut self) -> FakeSource {
        let cra_pres: HashSet<u32> = self
            .entries
            .iter()
            .filter(|e| e.rap == RapKind::Cra)
            .map(|e| e.pres_idx)
            .collect();
        for e in &mut self.entries {
            if e.leading == Leading::Skippable && cra_pres.contains(&(e.pres_idx + 1)) {
                e.leading = Leading::Decodable;
            }
        }
        self
    }

    /// H.264 sans réordonnancement : un IDR au début, puis un I non IDR avec SEI recovery point
    /// (`pres_span`) tous les `gop_len` images.
    #[must_use]
    pub fn recovery(gops: u32, gop_len: u32, pres_span: u32) -> FakeSource {
        let raw = (0..gops * gop_len)
            .map(|i| {
                let (picture, rap) = if i == 0 {
                    (PictureType::I, RapKind::Idr)
                } else if i % gop_len == 0 {
                    (
                        PictureType::I,
                        RapKind::Recovery {
                            pres_span,
                            broken_link: false,
                            exact: true,
                        },
                    )
                } else {
                    (PictureType::P, RapKind::None)
                };
                (i, picture, rap, Leading::None)
            })
            .collect();
        FakeSource::from_raw(Codec::H264, raw)
    }

    /// `count` images en ordre de décodage = ordre de présentation : des P, sauf les RAP donnés
    /// (`decode_idx`, nature ; une image I).
    #[must_use]
    pub fn with_raps(count: u32, raps: &[(u32, RapKind)]) -> FakeSource {
        let raw = (0..count)
            .map(|i| match raps.iter().find(|(d, _)| *d == i) {
                Some(&(_, rap)) => (i, PictureType::I, rap, Leading::None),
                None => (i, PictureType::P, RapKind::None, Leading::None),
            })
            .collect();
        FakeSource::from_raw(Codec::H264, raw)
    }

    /// Fichier coupé au milieu d'un GOP : `lead_in` images P sans RAP, puis des GOP fermés.
    #[must_use]
    pub fn starting_mid_gop(gops: u32, gop_len: u32, bframes: u32, lead_in: u32) -> FakeSource {
        let mut raw: Vec<Raw> = (0..lead_in)
            .map(|p| (p, PictureType::P, RapKind::None, Leading::None))
            .collect();
        raw.extend(closed_raw(gops, gop_len, bframes, lead_in));
        FakeSource::from_raw(Codec::H264, raw)
    }

    /// Nouvelle séquence à partir de l'image `at_pres` (ordre de présentation) : le décodeur
    /// factice sort ces images à la taille `size` (avant : celle de la fabrique).
    #[must_use]
    pub fn with_size_change(mut self, at_pres: u32, size: Size) -> FakeSource {
        self.size_change = Some((at_pres, size));
        self
    }

    /// Nouveau codec à partir de l'image `at` (décodage), comme au nouvel init d'une variante MP4
    /// (changements donnés dans l'ordre).
    #[must_use]
    pub fn with_codec_change(mut self, at: u32, codec: Codec) -> FakeSource {
        self.codec_changes.push((at, codec));
        self
    }

    /// Taille d'affichage de l'image `pres_idx`, `default` avant tout changement de séquence.
    fn size_of(&self, pres_idx: u32, default: Size) -> Size {
        match self.size_change {
            Some((at, size)) if pres_idx >= at => size,
            _ => default,
        }
    }

    /// Marque ces AU (par `decode_idx`) comme corrompues.
    #[must_use]
    pub fn with_corrupt(mut self, set: HashSet<u32>) -> FakeSource {
        self.corrupt = set;
        self
    }

    /// Donne à l'image `decode_idx` un début perdu, comme l'indexeur : ni type, ni point d'accès, ni
    /// rôle d'image de tête. Lire son AU est une erreur.
    ///
    /// # Panics
    /// Si l'image est hors de la source.
    #[must_use]
    pub fn with_start_lost(mut self, decode_idx: u32) -> FakeSource {
        let e = &mut self.entries[decode_idx as usize];
        e.picture = PictureType::Unknown;
        e.rap = RapKind::None;
        e.leading = Leading::None;
        e.start_lost = true;
        self
    }

    #[must_use]
    pub fn is_corrupt(&self, decode_idx: u32) -> bool {
        self.corrupt.contains(&decode_idx)
    }

    #[must_use]
    pub fn corrupt_set(&self) -> &HashSet<u32> {
        &self.corrupt
    }
}

impl AuSource for FakeSource {
    fn codec(&self) -> Codec {
        self.codec
    }

    fn codec_at(&self, decode_idx: u32) -> Codec {
        self.codec_changes
            .iter()
            .rev()
            .find(|(at, _)| *at <= decode_idx)
            .map_or(self.codec, |c| c.1)
    }

    fn len(&self) -> u32 {
        u32::try_from(self.entries.len()).expect("source trop longue")
    }

    fn entry(&self, decode_idx: u32) -> Option<FrameEntry> {
        self.entries.get(decode_idx as usize).copied()
    }

    fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
        self.by_pres.get(pres_idx as usize).copied()
    }

    fn pts_order(&self) -> PtsOrder {
        self.order
    }

    fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        if decode_idx >= self.len() {
            return Err(AuReadError::Other {
                kind: io::ErrorKind::InvalidInput,
                detail: "AU hors limites".into(),
            });
        }
        if self.entries[decode_idx as usize].start_lost {
            return Err(AuReadError::Other {
                kind: io::ErrorKind::InvalidData,
                detail: "AU au début perdu".into(),
            });
        }
        buf.clear();
        buf.extend_from_slice(&decode_idx.to_le_bytes());
        Ok(())
    }
}

/// Taille d'image par défaut du décodeur factice.
pub const FAKE_SIZE: Size = Size { w: 1280, h: 720 };

/// Oracle du simulateur : `pres_idx` lu dans les 4 premiers octets du plan de luminance, si l'image
/// est assez grande pour le porter.
#[must_use]
pub fn oracle(image: &Planes) -> Option<u32> {
    let head = image.planes.first()?.get(..4)?;
    Some(u32::from_le_bytes(head.try_into().ok()?))
}

/// Fabrique de [`FakeDecoder`] sur une [`FakeSource`].
///
/// Le jeu d'AU corrompues est celui de la source au moment de la création de la fabrique.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // simulateur : un drapeau par comportement injecté
pub struct FakeFactory {
    pub source: FakeSource,
    /// Décodage matériel disponible : `ModePref::Auto` ouvre alors un décodeur `Hardware`.
    pub hw_available: bool,
    /// Un décodeur matériel échoue (erreur `Gpu`, définitivement) au-delà de ce nombre d'appels à
    /// `receive`.
    pub hw_fail_after_receives: Option<u32>,
    /// Taille d'affichage des images décodées.
    pub size: Size,
    /// Retard du pipeline, en images, au-delà du réordonnancement.
    pub latency: u32,
    /// Délai simulé par AU envoyée.
    pub au_delay: Duration,
    /// L'erreur `InvalidData` d'une AU corrompue est renvoyée par le `receive` suivant au lieu de
    /// `send` (erreur différée, comme avec les threads d'images de libavcodec).
    pub deferred_corruption: bool,
    /// Avec `deferred_corruption` : appels à `receive` qui passent avant celui qui rend l'erreur.
    pub deferred_by: u32,
    /// Repli silencieux : en `ModePref::Auto` avec matériel disponible, le décodeur est ouvert
    /// « avec périphérique » mais sort des images logicielles ([`Decoder::silent_software`]).
    pub silent_sw: bool,
    /// Comme le pilote iHD : après une AU corrompue, un décodeur matériel renvoie une erreur `Gpu`
    /// (`EIO`) à chaque envoi d'AU jusqu'au RAP suivant, qu'il décode normalement.
    ///
    /// Il renvoie la même erreur pour une image dont une référence n'a jamais été envoyée (début
    /// perdu), images `Skippable` du RAP suivant comprises.
    pub eio_after_corrupt: bool,
    /// Avec `eio_after_corrupt` : le RAP suivant échoue aussi, et tout envoi suivant au décodeur
    /// matériel échoue (`Gpu`, à l'envoi seulement : `receive` n'échoue pas à sa place).
    pub eio_on_next_rap: bool,
    /// L'envoi de l'AU de ce `decode_idx` à un décodeur matériel échoue toujours (`Gpu`).
    pub hw_fail_on_send: Option<u32>,
    /// AU (`decode_idx`) acceptées sans erreur mais dont l'image ne sort jamais, comme une image
    /// qu'un vrai décodeur jette sans le signaler.
    pub silent_drop: HashSet<u32>,
    /// Après `send_eof`, tampon vide : `receive` rend `NeedInput` au lieu de `Drained` (décodeur
    /// qui réclame encore des données ; un envoi suivant échoue quand même, `Internal`).
    pub need_input_after_eof: bool,
    /// Ordre de sortie imposé, comme le POC d'un vrai décodeur : clé de sortie de chaque
    /// `decode_idx` (croissante = sortie plus tôt). `None` : sortie par `pts` croissant.
    pub output_key: Option<Vec<i64>>,
    /// Codec que l'appareil ne sait pas décoder : ouverture refusée (`Unsupported`).
    pub unsupported: Option<Codec>,
    /// Décodeurs ouverts et AU reçues, partagé avec les copies de la fabrique.
    pub log: Arc<Mutex<FakeLog>>,
}

/// Journal d'une [`FakeFactory`].
#[derive(Debug, Default)]
pub struct FakeLog {
    /// Décodeurs ouverts : codec et préférence.
    pub opened: Vec<(Codec, ModePref)>,
    /// AU reçues (`decode_idx`), tous décodeurs confondus.
    pub sent: Vec<u32>,
}

impl FakeFactory {
    /// Matériel disponible, sans échec, 1280×720, une image de latence, sans délai.
    #[must_use]
    pub fn new(source: &FakeSource) -> FakeFactory {
        FakeFactory {
            source: source.clone(),
            hw_available: true,
            hw_fail_after_receives: None,
            size: FAKE_SIZE,
            latency: 1,
            au_delay: Duration::ZERO,
            deferred_corruption: false,
            deferred_by: 0,
            silent_sw: false,
            eio_after_corrupt: false,
            eio_on_next_rap: false,
            hw_fail_on_send: None,
            silent_drop: HashSet::new(),
            need_input_after_eof: false,
            output_key: None,
            unsupported: None,
            log: Arc::default(),
        }
    }

    /// Clé de sortie de l'entrée `e` (voir [`Self::output_key`]).
    fn key_of(&self, e: &FrameEntry) -> i64 {
        output_key(self.output_key.as_deref(), e)
    }
}

/// Clé de sortie de `e` : `keys[decode_idx]` si un ordre est imposé, sinon son `pts`.
fn output_key(keys: Option<&[i64]>, e: &FrameEntry) -> i64 {
    keys.and_then(|k| k.get(e.decode_idx as usize).copied())
        .unwrap_or(e.pts)
}

impl FakeFactory {
    /// Nombre d'AU qu'il faut envoyer, à partir du point de départ du plan de décodage
    /// ([`crate::start_for`]), pour que le décodeur factice sorte l'image `pres_idx` (retard de
    /// `reorder + latency` images). Calculé depuis la source seule, sans passer par le Navigator.
    ///
    /// # Panics
    /// Si l'image est hors de la source ou non décodable.
    #[must_use]
    pub fn aus_until_output(&self, pres_idx: u32) -> u64 {
        let src = &self.source;
        let target = src.entry(src.decode_idx_of(pres_idx).expect("image hors source"));
        let target = target.expect("entrée absente");
        let start = crate::start_for(src, target.decode_idx).expect("image non décodable");
        let delay = (reorder_depth(src, self.output_key.as_deref()) + self.latency) as usize;
        let mut buf = BTreeSet::new();
        for (sent, d) in (1u64..).zip(start..src.len()) {
            buf.insert(self.key_of(&src.entry(d).expect("entrée absente")));
            while buf.len() > delay {
                if buf.pop_first() == Some(self.key_of(&target)) {
                    return sent;
                }
            }
        }
        panic!("l'image n'est jamais sortie");
    }
}

fn lock(log: &Mutex<FakeLog>) -> MutexGuard<'_, FakeLog> {
    log.lock().unwrap_or_else(PoisonError::into_inner)
}

impl DecoderFactory for FakeFactory {
    fn open(&self, codec: Codec, pref: ModePref) -> Result<Box<dyn Decoder>, DecodeError> {
        let known = codec == self.source.codec
            || self.source.codec_changes.iter().any(|(_, c)| *c == codec);
        if !known || self.unsupported == Some(codec) {
            return Err(DecodeError {
                kind: DecodeErrorKind::Unsupported,
                detail: format!("codec {codec:?} différent de celui de la source"),
            });
        }
        let hw = pref == ModePref::Auto && self.hw_available;
        lock(&self.log).opened.push((codec, pref));
        Ok(Box::new(FakeDecoder::new(self, codec, hw)))
    }
}

/// Nombre minimal d'images à garder en tampon pour sortir la source par clé de sortie croissante
/// (`pts`, ou l'ordre imposé `keys`).
fn reorder_depth(src: &FakeSource, keys: Option<&[i64]>) -> u32 {
    let in_order = |depth: usize| {
        let mut buf = BTreeSet::new();
        let mut last = i64::MIN;
        for e in &src.entries {
            buf.insert(output_key(keys, e));
            if buf.len() > depth {
                let pts = buf.pop_first().unwrap_or(i64::MAX);
                if pts < last {
                    return false;
                }
                last = pts;
            }
        }
        buf.first().is_none_or(|&pts| pts > last)
    };
    let depth = (0..src.entries.len()).find(|&d| in_order(d)).unwrap_or(0);
    u32::try_from(depth).unwrap_or(u32::MAX)
}

/// GOP en cours de décodage : son RAP et l'état de corruption de ses références.
#[derive(Debug, Clone, Copy)]
struct Gop {
    rap: FrameEntry,
    corrupt: bool,
}

/// Image décodée en attente de sortie.
#[derive(Debug, Clone, Copy)]
struct Pending {
    pres_idx: u32,
    pts: i64,
    corrupt: bool,
}

/// Décodeur simulé.
///
/// Il sort les images par `pts` croissant (ou dans l'ordre imposé par
/// [`FakeFactory::output_key`]), avec un retard de `reorder + latency` images. Une image
/// sans référence décodée depuis le dernier `reset` n'est pas émise : image qui précède le premier
/// RAP reçu, `Skippable` (ou image de l'intervalle de reprise d'un recovery point) dont le RAP
/// précédent n'a pas été reçu. Une AU corrompue renvoie `InvalidData` (depuis `send`, ou depuis le
/// `receive` suivant avec `deferred_corruption`) ; les images suivantes du même GOP (et les
/// `Skippable` du GOP suivant) sortent `corrupt`.
#[allow(clippy::struct_excessive_bools)] // simulateur : un drapeau par comportement injecté
pub struct FakeDecoder {
    src: FakeSource,
    /// Codec ouvert : une AU d'un autre codec est une erreur `Internal`.
    codec: Codec,
    log: Arc<Mutex<FakeLog>>,
    /// Décodage matériel effectif.
    hw: bool,
    /// Ouvert « avec périphérique » mais sortie logicielle (repli silencieux).
    silent: bool,
    fail_after: Option<u32>,
    size: Size,
    latency: u32,
    delay: Duration,
    reorder: u32,
    /// Voir [`FakeFactory::output_key`].
    keys: Option<Vec<i64>>,
    receives: u32,
    failed: bool,
    deferred: bool,
    deferred_by: u32,
    /// Erreur différée, et appels à `receive` qui passent encore avant elle.
    pending_error: Option<(u32, DecodeError)>,
    /// Voir [`FakeFactory::eio_after_corrupt`] et [`FakeFactory::eio_on_next_rap`].
    eio_after_corrupt: bool,
    eio_on_next_rap: bool,
    /// Envois en échec `Gpu` jusqu'au prochain RAP (après une AU corrompue).
    eio_until_rap: bool,
    /// Tout envoi échoue (`Gpu`) : panne simulée à l'envoi.
    send_dead: bool,
    fail_on_send: Option<u32>,
    /// Voir [`FakeFactory::silent_drop`].
    silent_drop: HashSet<u32>,
    /// Voir [`FakeFactory::need_input_after_eof`].
    need_input_after_eof: bool,
    /// Mode effectif : logiciel dès l'ouverture sans périphérique, sinon connu à la première
    /// image sortie.
    mode: DecodeMode,
    eof: bool,
    buffer: BTreeMap<i64, Pending>,
    gop: Option<Gop>,
    prev_gop: Option<Gop>,
    stats: DecoderStats,
}

impl FakeDecoder {
    /// Décodeur `hw_attached` (ouvert avec un périphérique) ou logiciel. Avec `silent_sw`, un
    /// décodeur attaché sort des images logicielles.
    fn new(f: &FakeFactory, codec: Codec, hw_attached: bool) -> FakeDecoder {
        let silent = hw_attached && f.silent_sw;
        FakeDecoder {
            src: f.source.clone(),
            codec,
            log: Arc::clone(&f.log),
            hw: hw_attached && !silent,
            silent,
            fail_after: f.hw_fail_after_receives,
            size: f.size,
            latency: f.latency,
            delay: f.au_delay,
            reorder: reorder_depth(&f.source, f.output_key.as_deref()),
            keys: f.output_key.clone(),
            receives: 0,
            failed: false,
            deferred: f.deferred_corruption,
            deferred_by: f.deferred_by,
            pending_error: None,
            eio_after_corrupt: f.eio_after_corrupt,
            eio_on_next_rap: f.eio_on_next_rap,
            eio_until_rap: false,
            send_dead: false,
            fail_on_send: f.hw_fail_on_send,
            silent_drop: f.silent_drop.clone(),
            need_input_after_eof: f.need_input_after_eof,
            // Sans périphérique : logiciel dès l'ouverture ; avec : inconnu jusqu'à la 1re image.
            mode: if hw_attached {
                DecodeMode::Unknown
            } else {
                DecodeMode::Software
            },
            eof: false,
            buffer: BTreeMap::new(),
            gop: None,
            prev_gop: None,
            stats: DecoderStats::default(),
        }
    }

    fn check_failed(&self) -> Result<(), DecodeError> {
        if self.failed {
            return Err(error(DecodeErrorKind::Gpu, "périphérique perdu"));
        }
        Ok(())
    }

    /// Une image au début perdu sépare `e` du RAP `rap`.
    fn lost_since(&self, rap: &FrameEntry, e: &FrameEntry) -> bool {
        (rap.decode_idx..e.decode_idx).any(|d| self.src.entry(d).is_some_and(|e| e.start_lost))
    }

    /// `e` est une image de tête sautable du dernier RAP reçu ([`FrameEntry::leads`]).
    fn leads(&self, e: &FrameEntry) -> bool {
        self.gop
            .is_some_and(|gop| e.leads(&gop.rap, self.lost_since(&gop.rap, e)))
    }

    /// Une image au début perdu sépare `e` du RAP d'où viennent ses références.
    fn misses_reference(&self, e: &FrameEntry) -> bool {
        if e.rap != RapKind::None {
            return false;
        }
        let window = self.gop.is_some_and(|gop| {
            matches!(gop.rap.rap, RapKind::Recovery { pres_span, .. }
                if e.pres_idx < gop.rap.pres_idx.saturating_add(pres_span))
        });
        let from = match self.prev_gop {
            Some(prev) if window || self.leads(e) => Some(prev),
            _ => self.gop,
        };
        from.is_some_and(|gop| self.lost_since(&gop.rap, e))
    }

    /// Image `e` reçue intacte : la garde en tampon si ses références sont décodées.
    fn accept(&mut self, e: FrameEntry) {
        if e.rap != RapKind::None {
            self.prev_gop = self.gop.take();
            self.gop = Some(Gop {
                rap: e,
                corrupt: false,
            });
        }
        let Some(gop) = self.gop else { return };
        let leads = self.leads(&e);
        // Lien rompu : les images en tête d'un BLA ne sont jamais produites.
        if leads && gop.rap.rap == RapKind::Bla {
            return;
        }
        let needs_prev = leads
            || matches!(gop.rap.rap, RapKind::Recovery { pres_span, .. }
                if e.rap == RapKind::None
                    && e.pres_idx < gop.rap.pres_idx.saturating_add(pres_span));
        let corrupt = match (needs_prev, self.prev_gop) {
            (false, _) => gop.corrupt,
            (true, Some(prev)) => gop.corrupt || prev.corrupt,
            (true, None) => return,
        };
        self.buffer.insert(
            output_key(self.keys.as_deref(), &e),
            Pending {
                pres_idx: e.pres_idx,
                pts: e.pts,
                corrupt,
            },
        );
    }

    /// Image NV12 à la taille de sortie, `pres_idx` dans les 4 premiers octets.
    fn render(pres_idx: u32, out: Size) -> Planes {
        let (w, h) = (out.w as usize, out.h as usize);
        let uv_stride = w.div_ceil(2) * 2;
        let mut y = vec![0x80; w * h];
        for (dst, src) in y.iter_mut().zip(pres_idx.to_le_bytes()) {
            *dst = src;
        }
        Planes {
            layout: PixelLayout::SemiPlanar8,
            size: out,
            planes: vec![y, vec![0x80; uv_stride * h.div_ceil(2)]],
            strides: vec![out.w, u32::try_from(uv_stride).unwrap_or(u32::MAX)],
        }
    }
}

fn error(kind: DecodeErrorKind, detail: &str) -> DecodeError {
    DecodeError {
        kind,
        detail: detail.to_owned(),
    }
}

impl Decoder for FakeDecoder {
    fn mode(&self) -> DecodeMode {
        self.mode
    }

    fn latency(&self) -> u32 {
        self.latency
    }

    fn silent_software(&self) -> bool {
        self.silent && self.mode == DecodeMode::Software
    }

    fn send(&mut self, pts: i64, au: &[u8]) -> Result<(), DecodeError> {
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        self.check_failed()?;
        if self.eof {
            return Err(error(
                DecodeErrorKind::Internal,
                "envoi après send_eof sans reset",
            ));
        }
        let entry = <[u8; 4]>::try_from(au)
            .ok()
            .map(u32::from_le_bytes)
            .and_then(|d| self.src.entry(d))
            .ok_or_else(|| error(DecodeErrorKind::InvalidData, "AU illisible"))?;
        lock(&self.log).sent.push(entry.decode_idx);
        if self.src.codec_at(entry.decode_idx) != self.codec {
            return Err(error(DecodeErrorKind::Internal, "AU d'un autre codec"));
        }
        if entry.pts != pts {
            return Err(error(
                DecodeErrorKind::Internal,
                "pts différent de celui de l'AU",
            ));
        }
        if self.eio_until_rap {
            if entry.rap == RapKind::None {
                return Err(error(DecodeErrorKind::Gpu, "EIO après une AU corrompue"));
            }
            self.eio_until_rap = false;
            self.send_dead = self.eio_on_next_rap;
        }
        if self.send_dead || (self.hw && self.fail_on_send == Some(entry.decode_idx)) {
            return Err(error(DecodeErrorKind::Gpu, "EIO à l'envoi"));
        }
        if self.hw && self.eio_after_corrupt && self.misses_reference(&entry) {
            return Err(error(DecodeErrorKind::Gpu, "EIO : référence absente"));
        }
        if self.src.is_corrupt(entry.decode_idx) {
            self.eio_until_rap = self.hw && self.eio_after_corrupt;
            if entry.rap == RapKind::None {
                if let Some(gop) = &mut self.gop {
                    gop.corrupt = true;
                }
            } else {
                self.prev_gop = self.gop.take();
                self.gop = Some(Gop {
                    rap: entry,
                    corrupt: true,
                });
            }
            let e = error(DecodeErrorKind::InvalidData, "AU corrompue");
            if self.deferred {
                self.pending_error = Some((self.deferred_by, e));
                return Ok(());
            }
            return Err(e);
        }
        if !self.silent_drop.contains(&entry.decode_idx) {
            self.accept(entry);
        }
        Ok(())
    }

    fn send_eof(&mut self) -> Result<(), DecodeError> {
        self.check_failed()?;
        self.eof = true;
        Ok(())
    }

    fn receive(&mut self, want: &dyn Fn(i64) -> Option<Viewport>) -> Result<Received, DecodeError> {
        self.check_failed()?;
        self.receives = self.receives.saturating_add(1);
        if self.hw && self.fail_after.is_some_and(|n| self.receives > n) {
            self.failed = true;
            self.check_failed()?;
        }
        match self.pending_error.take() {
            Some((0, e)) => return Err(e),
            Some((n, e)) => self.pending_error = Some((n - 1, e)),
            None => {}
        }
        let delay = (self.reorder + self.latency) as usize;
        let ready = self.buffer.len() > delay || (self.eof && !self.buffer.is_empty());
        if !ready {
            return Ok(if self.eof && !self.need_input_after_eof {
                Received::Drained
            } else {
                Received::NeedInput
            });
        }
        let Some((_, p)) = self.buffer.pop_first() else {
            return Ok(if self.need_input_after_eof {
                Received::NeedInput
            } else {
                Received::Drained
            });
        };
        let pts = p.pts;
        self.mode = if self.hw {
            DecodeMode::Hardware
        } else {
            DecodeMode::Software
        };
        let Some(vp) = want(pts) else {
            return Ok(Received::Discarded { pts });
        };
        let size = self.src.size_of(p.pres_idx, self.size);
        let vp = vp
            .normalized(size)
            .map_err(|e| error(DecodeErrorKind::Unsupported, &format!("viewport : {e}")))?;
        self.stats.converted += 1;
        let full = Rect {
            x: 0,
            y: 0,
            w: size.w,
            h: size.h,
        };
        if self.hw && vp.region == full && !vp.is_reduced() {
            self.stats.full_res_transfers += 1;
        }
        Ok(Received::Frame {
            pts,
            image: FakeDecoder::render(p.pres_idx, vp.out),
            corrupt: p.corrupt,
            full: size,
        })
    }

    fn reset(&mut self) {
        self.eof = false;
        self.buffer.clear();
        self.gop = None;
        self.prev_gop = None;
        self.pending_error = None;
        self.eio_until_rap = false;
    }

    fn stats(&self) -> DecoderStats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_gops_reorders_b_frames() {
        let s = FakeSource::closed_gops(2, 6, 2);
        assert_eq!(s.len(), 12);
        assert_eq!(s.codec(), Codec::H264);
        // GOP 0 en ordre de décodage : I0 P3 B1 B2 P5 B4.
        let pres: Vec<u32> = (0..6).map(|d| s.entry(d).unwrap().pres_idx).collect();
        assert_eq!(pres, [0, 3, 1, 2, 5, 4]);
        assert_eq!(s.entry(6).unwrap().rap, RapKind::Idr);
        for d in 0..12 {
            let e = s.entry(d).unwrap();
            assert_eq!(e.pts, i64::from(e.pres_idx) * PTS_STEP);
            assert_eq!(s.decode_idx_of(e.pres_idx), Some(d));
        }
        assert_eq!(s.decode_idx_of(12), None);
        assert!(s.entry(12).is_none());
    }

    #[test]
    fn open_gops_has_leading_pictures() {
        let s = FakeSource::open_gops(2, 8, 2);
        assert_eq!(s.len(), 16);
        assert_eq!(s.codec(), Codec::Hevc);
        let e = s.entry(0).unwrap();
        assert_eq!((e.rap, e.pres_idx), (RapKind::Cra, 2));
        assert_eq!(s.entry(1).unwrap().leading, Leading::Skippable);
        assert_eq!(s.entry(2).unwrap().leading, Leading::Skippable);
        let radl = FakeSource::open_gops(2, 8, 2).with_radl();
        assert_eq!(radl.entry(1).unwrap().leading, Leading::Skippable);
        assert_eq!(radl.entry(2).unwrap().leading, Leading::Decodable);
    }

    #[test]
    fn decode_order_shape() {
        let s = FakeSource::decode_order(3, 12, 2);
        assert_eq!(s.len(), 36);
        assert_eq!(s.pts_order(), PtsOrder::Decode);
        assert_eq!(
            FakeSource::closed_gops(1, 4, 0).pts_order(),
            PtsOrder::Presentation
        );
        let closed = FakeSource::closed_gops(3, 12, 2);
        for d in 0..36 {
            let (e, c) = (s.entry(d).unwrap(), closed.entry(d).unwrap());
            assert_eq!((e.decode_idx, e.pres_idx), (d, d));
            assert_eq!(e.pts, i64::from(d) * PTS_STEP);
            assert_eq!((e.picture, e.rap, e.leading), (c.picture, c.rap, c.leading));
            assert_eq!(s.decode_idx_of(d), Some(d));
        }
    }

    #[test]
    fn au_content_is_decode_idx_le() {
        let s = FakeSource::closed_gops(1, 4, 0);
        let mut buf = vec![9; 10];
        s.read_au(3, &mut buf).unwrap();
        assert_eq!(buf, 3u32.to_le_bytes());
        assert!(s.read_au(4, &mut buf).is_err());
    }

    #[test]
    fn corrupt_marking() {
        let s = FakeSource::closed_gops(1, 4, 0).with_corrupt(HashSet::from([2]));
        assert!(s.is_corrupt(2));
        assert!(!s.is_corrupt(1));
        assert_eq!(s.corrupt_set().len(), 1);
    }

    #[test]
    fn recovery_and_mid_gop_shapes() {
        let r = FakeSource::recovery(3, 5, 2);
        assert_eq!(r.entry(0).unwrap().rap, RapKind::Idr);
        assert_eq!(
            r.entry(5).unwrap().rap,
            RapKind::Recovery {
                pres_span: 2,
                broken_link: false,
                exact: true
            }
        );
        let m = FakeSource::starting_mid_gop(2, 4, 0, 3);
        assert_eq!(m.entry(2).unwrap().rap, RapKind::None);
        assert_eq!(m.entry(3).unwrap().rap, RapKind::Idr);
        assert_eq!(m.len(), 11);
    }

    /// Décode `from..to` (ordre de décodage) après un `reset`, vide, et rend les images sorties :
    /// (`pres_idx` lu par l'oracle, `corrupt`).
    fn decode_range(
        dec: &mut dyn Decoder,
        src: &FakeSource,
        from: u32,
        to: u32,
    ) -> Vec<(u32, bool)> {
        let vp = Viewport::fit(FAKE_SIZE, Size { w: 32, h: 18 });
        let mut out = Vec::new();
        let mut collect = |dec: &mut dyn Decoder| loop {
            match dec.receive(&|_| Some(vp)).unwrap() {
                Received::Frame {
                    image,
                    corrupt,
                    full,
                    ..
                } => {
                    assert_eq!(full, FAKE_SIZE);
                    out.push((oracle(&image).unwrap(), corrupt));
                }
                Received::NeedInput | Received::Drained => break,
                Received::Discarded { .. } => unreachable!(),
            }
        };
        dec.reset();
        let mut buf = Vec::new();
        for d in from..to {
            src.read_au(d, &mut buf).unwrap();
            let r = dec.send(src.entry(d).unwrap().pts, &buf);
            assert_eq!(r.is_err(), src.is_corrupt(d));
            collect(dec);
        }
        dec.send_eof().unwrap();
        collect(dec);
        out
    }

    fn open(src: &FakeSource, pref: ModePref) -> Box<dyn Decoder> {
        FakeFactory::new(src).open(src.codec(), pref).unwrap()
    }

    fn pres(out: &[(u32, bool)]) -> Vec<u32> {
        out.iter().map(|(p, _)| *p).collect()
    }

    #[test]
    fn decoder_outputs_in_pts_order() {
        let s = FakeSource::closed_gops(2, 8, 2);
        let mut dec = open(&s, ModePref::Auto);
        assert_eq!(dec.mode(), DecodeMode::Unknown);
        assert_eq!(dec.latency(), 1);
        let out = decode_range(&mut *dec, &s, 0, 16);
        assert_eq!(pres(&out), (0..16).collect::<Vec<_>>());
        assert_eq!(dec.mode(), DecodeMode::Hardware);
        assert_eq!(dec.stats().converted, 16);
        assert_eq!(dec.stats().full_res_transfers, 0);
        assert_eq!(reorder_depth(&s, None), 1);
        assert_eq!(reorder_depth(&FakeSource::recovery(2, 4, 1), None), 0);
    }

    #[test]
    fn decoder_follows_an_imposed_output_order() {
        // Ordre de sortie distinct des `pts` (POC d'un vrai décodeur) : I0, puis 2, 3, 1.
        let s = FakeSource::closed_gops(1, 4, 0);
        let f = FakeFactory {
            output_key: Some(vec![0, 3, 1, 2]),
            ..FakeFactory::new(&s)
        };
        assert_eq!(reorder_depth(&s, f.output_key.as_deref()), 1);
        let mut dec = f.open(s.codec(), ModePref::SoftwareOnly).unwrap();
        let out = decode_range(&mut *dec, &s, 0, 4);
        assert_eq!(pres(&out), [0, 2, 3, 1]);
        assert_eq!(f.aus_until_output(2), 4);
    }

    #[test]
    fn decoder_drops_pictures_without_references() {
        // RASL du CRA 8 (images 8 et 9) : émises seulement si le CRA 0 a été reçu.
        let s = FakeSource::open_gops(3, 8, 2);
        let mut dec = open(&s, ModePref::SoftwareOnly);
        assert_eq!(
            pres(&decode_range(&mut *dec, &s, 8, 16)),
            (10..16).collect::<Vec<_>>()
        );
        assert_eq!(
            pres(&decode_range(&mut *dec, &s, 0, 16)),
            (2..16).collect::<Vec<_>>()
        );
        assert_eq!(dec.mode(), DecodeMode::Software);
        // Images avant le premier RAP reçu.
        let m = FakeSource::starting_mid_gop(1, 4, 0, 3);
        let mut dec = open(&m, ModePref::Auto);
        assert_eq!(pres(&decode_range(&mut *dec, &m, 0, 7)), [3, 4, 5, 6]);
        // Intervalle de reprise d'un recovery point sans RAP précédent.
        let r = FakeSource::recovery(3, 10, 3);
        let mut dec = open(&r, ModePref::Auto);
        let out = pres(&decode_range(&mut *dec, &r, 10, 20));
        assert_eq!(out, [10, 13, 14, 15, 16, 17, 18, 19]);
        assert_eq!(
            pres(&decode_range(&mut *dec, &r, 0, 14)),
            (0..14).collect::<Vec<_>>()
        );
    }

    #[test]
    fn corruption_propagates_within_gop_and_to_leading_pictures() {
        // AU 5 corrompue dans le GOP 0 ; le RAP du GOP 2 (décodage 16) aussi.
        let s = FakeSource::open_gops(3, 8, 2).with_corrupt(HashSet::from([5, 16]));
        let mut dec = open(&s, ModePref::Auto);
        let out = decode_range(&mut *dec, &s, 0, 24);
        let corrupt: Vec<u32> = out.iter().filter(|(_, c)| *c).map(|(p, _)| *p).collect();
        let pres_of = |d: u32| s.entry(d).unwrap().pres_idx;
        let gop0_after: Vec<u32> = (6..8).map(pres_of).collect();
        // Images du GOP 0 après l'AU 5, RASL du GOP 1 (8 et 9), images du GOP 2 après son RAP.
        let mut expected: Vec<u32> = gop0_after;
        expected.extend([8, 9]);
        expected.extend((17..24).map(pres_of));
        expected.sort_unstable();
        assert_eq!(corrupt, expected);
        assert!(!pres(&out).contains(&pres_of(5)));
        assert!(!pres(&out).contains(&pres_of(16)));
    }

    #[test]
    fn decoder_rejects_misuse() {
        let s = FakeSource::closed_gops(1, 4, 0);
        let mut dec = open(&s, ModePref::Auto);
        let err = dec.send(0, &[0, 0, 0]).unwrap_err();
        assert_eq!(err.kind, DecodeErrorKind::InvalidData);
        assert_eq!(
            dec.send(0, &9u32.to_le_bytes()).unwrap_err().kind,
            DecodeErrorKind::InvalidData
        );
        assert_eq!(
            dec.send(1, &0u32.to_le_bytes()).unwrap_err().kind,
            DecodeErrorKind::Internal
        );
        dec.send(0, &0u32.to_le_bytes()).unwrap();
        dec.send_eof().unwrap();
        assert_eq!(
            dec.send(PTS_STEP, &1u32.to_le_bytes()).unwrap_err().kind,
            DecodeErrorKind::Internal
        );
        // Viewport impossible à normaliser : `Unsupported`, qui ne déclenche jamais le repli.
        let empty = Viewport {
            region: Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            out: Size { w: 2, h: 2 },
        };
        assert_eq!(
            dec.receive(&|_| Some(empty)).unwrap_err().kind,
            DecodeErrorKind::Unsupported
        );
        assert_eq!(dec.receive(&|_| None).unwrap(), Received::Drained);
        dec.reset();
        dec.send(0, &0u32.to_le_bytes()).unwrap();
        assert_eq!(dec.receive(&|_| None).unwrap(), Received::NeedInput);
    }

    #[test]
    fn hardware_failure_is_injected_after_receives() {
        let s = FakeSource::closed_gops(1, 8, 0);
        let f = FakeFactory {
            hw_fail_after_receives: Some(2),
            ..FakeFactory::new(&s)
        };
        let mut dec = f.open(Codec::H264, ModePref::Auto).unwrap();
        assert!(dec.receive(&|_| None).is_ok());
        assert!(dec.receive(&|_| None).is_ok());
        assert_eq!(
            dec.receive(&|_| None).unwrap_err().kind,
            DecodeErrorKind::Gpu
        );
        assert_eq!(
            dec.send(0, &0u32.to_le_bytes()).unwrap_err().kind,
            DecodeErrorKind::Gpu
        );
        assert_eq!(dec.send_eof().unwrap_err().kind, DecodeErrorKind::Gpu);
        dec.reset();
        assert_eq!(
            dec.receive(&|_| None).unwrap_err().kind,
            DecodeErrorKind::Gpu
        );
        // Le décodeur logiciel n'est pas concerné.
        let mut sw = f.open(Codec::H264, ModePref::SoftwareOnly).unwrap();
        for _ in 0..5 {
            assert!(sw.receive(&|_| None).is_ok());
        }
        // Sans matériel, `Auto` ouvre un décodeur logiciel.
        let no_hw = FakeFactory {
            hw_available: false,
            ..f
        };
        let mut dec = no_hw.open(Codec::H264, ModePref::Auto).unwrap();
        assert_eq!(decode_range(&mut *dec, &s, 0, 8).len(), 8);
        assert_eq!(dec.mode(), DecodeMode::Software);
    }

    #[test]
    fn full_resolution_transfers_are_counted_in_hardware() {
        let s = FakeSource::closed_gops(1, 2, 0);
        let f = FakeFactory {
            size: Size { w: 64, h: 32 },
            latency: 0,
            ..FakeFactory::new(&s)
        };
        let full = Viewport::fit(f.size, f.size);
        for (pref, transfers) in [(ModePref::Auto, 1), (ModePref::SoftwareOnly, 0)] {
            let mut dec = f.open(Codec::H264, pref).unwrap();
            dec.send(0, &0u32.to_le_bytes()).unwrap();
            let Received::Frame { image, .. } = dec.receive(&|_| Some(full)).unwrap() else {
                panic!("image attendue");
            };
            assert_eq!(image.size, f.size);
            assert_eq!(image.byte_len(), 64 * 32 * 3 / 2);
            assert_eq!(dec.stats().full_res_transfers, transfers);
        }
    }

    #[test]
    fn au_delay_is_simulated() {
        let s = FakeSource::closed_gops(1, 2, 0);
        let f = FakeFactory {
            au_delay: Duration::from_millis(5),
            ..FakeFactory::new(&s)
        };
        let mut dec = f.open(Codec::H264, ModePref::Auto).unwrap();
        let t = std::time::Instant::now();
        dec.send(0, &0u32.to_le_bytes()).unwrap();
        assert!(t.elapsed() >= Duration::from_millis(5));
    }

    #[test]
    fn oracle_needs_four_bytes() {
        let tiny = FakeDecoder::render(7, Size { w: 1, h: 1 });
        assert_eq!(tiny.planes[0].len(), 1);
        assert_eq!(tiny.planes[1].len(), 2);
        assert_eq!(oracle(&tiny), None);
        let odd = FakeDecoder::render(7, Size { w: 3, h: 3 });
        assert_eq!(oracle(&odd), Some(7));
        assert_eq!(odd.strides, [3, 4]);
        assert_eq!(odd.planes[1].len(), 8);
    }
}
