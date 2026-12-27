//! Lecture bornée de la **tête** des échantillons vidéo pendant l'indexation (PERF.MP4.OPEN.01),
//! convertie en Annex B pour le découpeur de `ma-es`.
//!
//! - **Fenêtre** : les [`HEAD_BYTES`] premiers octets de l'échantillon, lus avec ceux de ses
//!   voisins d'une même série ([`run_end`]) en une seule lecture.
//! - **Unités lues** (H.264, HEVC) : longueurs et en-têtes, dans l'ordre ; un jeu de paramètres
//!   entier (au plus `MAX_PARAM_SET_BYTES`), toute autre unité sur au plus `MAX_HEADER_BYTES`,
//!   la 1re tranche sur au plus `MAX_HEADER_BYTES` (au moins [`SLICE_HEAD_BYTES`] ou toute
//!   l'unité), et rien après elle. Ce que la fenêtre ne couvre pas d'une unité à lire est lu en
//!   plus (cas rare : SEI ou jeux longs en tête). Au plus [`MAX_HEAD_UNITS`] unités par
//!   échantillon.
//! - **MPEG-2** : la fenêtre seule (en-têtes de séquence, de GOP et d'image).
//! - Une unité coupée perd ses octets nuls de fin : collés au code de début suivant, ils en
//!   feraient un code de 4 octets qui déborderait sur l'échantillon précédent.
//! - **Jeux insérés** : devant un échantillon synchrone (`stss`), les jeux de l'entrée, après une
//!   AUD de tête (comme `to_annex_b`).
//!
//! Chaque morceau converti est rapporté au fichier ([`Span`]) : unité du flux à son offset,
//! jeu inséré à l'offset de sa boîte de configuration (`avcC`/`hvcC`).

use ma_bmff::Sample;
use ma_core::Codec;
use ma_es::{ContainerHdr, MAX_HEADER_BYTES, MAX_PARAM_SET_BYTES, is_slice};

use super::annexb::{START_CODE, is_aud, read_len};

/// Octets de la fenêtre lue en tête de chaque échantillon vidéo.
pub const HEAD_BYTES: usize = 4096;
/// Octets d'une 1re tranche lus au moins (ou toute l'unité) : en-tête lu par le découpeur au
/// niveau `Full` (`MAX_SLICE_HEADER_BYTES` de `ma-es`).
pub(crate) const SLICE_HEAD_BYTES: usize = 1024;
/// Unités examinées au plus dans la tête d'un échantillon.
pub(crate) const MAX_HEAD_UNITS: usize = 64;
/// Série lue en une fois, au plus (source locale).
const LOCAL_RUN_BYTES: u64 = 1 << 20;
/// Série lue en une fois, au plus (ressource distante ; aussi le grain de l'annulation).
const REMOTE_RUN_BYTES: u64 = 2 << 20;
/// Écart au plus entre deux têtes voisines d'une même série distante (Ruling 18 de M8b) : au-delà,
/// une requête de plus coûte moins que les octets sautés.
pub(crate) const REMOTE_MAX_GAP: u64 = 64 << 10;

/// Configuration d'une entrée d'échantillon vidéo, pour la conversion en Annex B.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EntryConf {
    /// Codec de l'entrée (sans objet si elle n'est pas utilisable).
    pub(crate) codec: Codec,
    /// Timescale de la piste dans l'init de l'entrée (un nouvel init peut en changer).
    pub(crate) timescale: u32,
    /// Taille du préfixe de longueur (0 : MPEG-2, échantillon recopié).
    pub(crate) length_size: u8,
    /// Jeux insérés devant un échantillon synchrone, dans l'ordre (VPS, SPS, PPS).
    pub(crate) params: Vec<Vec<u8>>,
    /// Offset de la boîte de configuration (`avcC`, `hvcC`), offset des jeux insérés.
    pub(crate) config_offset: u64,
    /// Entrée chiffrée (`sinf`).
    pub(crate) encrypted: bool,
    /// Entrée du codec de son init (celui de la 1re entrée prise en charge) : sinon (autre codec
    /// du même init, entrée non vidéo), ses échantillons ne sont ni analysés ni rendus.
    pub(crate) usable: bool,
    /// Métadonnées HDR et Dolby Vision de l'entrée (boîtes, SEI du `hvcC`).
    pub(crate) hdr: ContainerHdr,
}

/// Morceau de la tête convertie rapporté au fichier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    /// Début dans la tête convertie (1er octet après le code de début, ou de l'échantillon
    /// MPEG-2).
    pub(crate) conv: u64,
    pub(crate) len: u64,
    /// Offset du fichier du 1er octet (jeu inséré : offset de la boîte de configuration).
    pub(crate) file: u64,
    pub(crate) inserted: bool,
}

/// Tête convertie d'un échantillon.
#[derive(Debug, Default)]
pub(crate) struct Head {
    pub(crate) bytes: Vec<u8>,
    /// Morceaux, offsets relatifs au début de `bytes`.
    pub(crate) spans: Vec<Span>,
    /// Jeux de l'entrée insérés.
    pub(crate) inserted: bool,
    /// Jeux de paramètres lus dans l'échantillon (ils remplacent ceux de l'entrée).
    pub(crate) inband: bool,
    /// Tête coupée à [`MAX_HEAD_UNITS`] unités avant sa 1re tranche.
    pub(crate) units_cut: bool,
}

/// Fin (exclusive) de la série de lecture qui commence à `samples[from]` : échantillons contigus
/// du même morceau ; en local, seulement tant que chaque échantillon tient dans la fenêtre (une
/// lecture n'y couvre jamais plus que les têtes) ; en distant, tant que l'écart entre deux
/// têtes voisines reste sous [`REMOTE_MAX_GAP`] (une requête par morceau de petits
/// échantillons, une par tête pour de gros échantillons) ; dans la limite des octets d'une
/// série.
pub(crate) fn run_end(samples: &[Sample], from: usize, remote: bool) -> usize {
    let Some(first) = samples.get(from) else {
        return from;
    };
    let cap = if remote {
        REMOTE_RUN_BYTES
    } else {
        LOCAL_RUN_BYTES
    };
    let mut end = from + 1;
    while let (Some(cur), Some(next)) = (samples.get(end - 1), samples.get(end)) {
        let contiguous = cur.offset.checked_add(u64::from(cur.size)) == Some(next.offset);
        let gap = next.offset.saturating_sub(window_end(cur));
        let fits = if remote {
            gap <= REMOTE_MAX_GAP
        } else {
            gap == 0
        };
        let span = window_end(next).saturating_sub(first.offset);
        if !(contiguous && fits && next.chunk == cur.chunk && span <= cap) {
            break;
        }
        end += 1;
    }
    end
}

/// Fin de la fenêtre de tête de `s` dans le fichier.
pub(crate) fn window_end(s: &Sample) -> u64 {
    s.offset + u64::from(s.size).min(HEAD_BYTES as u64)
}

/// Unité à lire : jeu de paramètres, tranche, autre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitKind {
    Param,
    Slice,
    Other,
}

fn unit_kind(codec: Codec, first: u8) -> UnitKind {
    let (t, param) = match codec {
        Codec::H264 => {
            let t = first & 0x1F;
            (t, matches!(t, 7 | 8 | 13 | 15))
        }
        Codec::Hevc => {
            let t = (first >> 1) & 0x3F;
            (t, matches!(t, 32..=34))
        }
        Codec::Mpeg2 => return UnitKind::Other,
    };
    if param {
        UnitKind::Param
    } else if is_slice(codec, t) {
        UnitKind::Slice
    } else {
        UnitKind::Other
    }
}

/// Octets de la tête lus hors de la fenêtre : `(offset, longueur)` → octets.
pub(crate) type Fetch<'a> = dyn FnMut(u64, usize) -> Result<Vec<u8>, ma_io::IoError> + 'a;

/// Octets `[at, at + n)` de l'échantillon : de la fenêtre `window` (octets à partir de
/// `s.offset`), sinon lus par `fetch`.
fn bytes_of(
    s: &Sample,
    window: &[u8],
    at: usize,
    n: usize,
    fetch: &mut Fetch<'_>,
) -> Result<Vec<u8>, ma_io::IoError> {
    match window.get(at..at + n) {
        Some(b) => Ok(b.to_vec()),
        None => fetch(s.offset + at as u64, n),
    }
}

/// Retire les octets nuls de fin d'une unité coupée (voir le module).
fn trim_zeros(mut b: Vec<u8>) -> Vec<u8> {
    while b.last() == Some(&0) {
        b.pop();
    }
    b
}

/// Tête convertie de l'échantillon `s` d'entrée `entry` (voir le module) ; `window` : ses
/// premiers octets déjà lus (au plus sa taille), `insert` : jeux de l'entrée à insérer.
///
/// # Errors
/// Celle d'une lecture faite hors de la fenêtre.
#[allow(clippy::too_many_lines)] // Un seul parcours des unités, lu d'un tenant.
pub(crate) fn head_of(
    codec: Codec,
    s: &Sample,
    entry: &EntryConf,
    window: &[u8],
    insert: bool,
    fetch: &mut Fetch<'_>,
) -> Result<Head, ma_io::IoError> {
    let mut head = Head::default();
    let size = s.size as usize;
    if entry.length_size == 0 {
        let n = size.min(window.len());
        let mut b = window[..n].to_vec();
        if n < size {
            b = trim_zeros(b);
        }
        head.spans.push(Span {
            conv: 0,
            len: b.len() as u64,
            file: s.offset,
            inserted: false,
        });
        head.bytes = b;
        return Ok(head);
    }
    let l = usize::from(entry.length_size);
    // Unités lues : offset dans l'échantillon et octets gardés.
    let mut units: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut pos = 0usize;
    while pos + l <= size && units.len() < MAX_HEAD_UNITS {
        let len_bytes = bytes_of(s, window, pos, l, fetch)?;
        let Some(n) = read_len(&len_bytes, 0, entry.length_size) else {
            break;
        };
        let start = pos + l;
        if n == 0 {
            pos = start;
            continue;
        }
        if start.checked_add(n).is_none_or(|e| e > size) {
            // Longueur hors de l'échantillon : la tête s'arrête (la lecture de l'AU le dira).
            break;
        }
        let first = bytes_of(s, window, start, 1, fetch)?[0];
        let kind = unit_kind(codec, first);
        let (want, need) = match kind {
            UnitKind::Param => {
                let w = n.min(MAX_PARAM_SET_BYTES);
                (w, w)
            }
            UnitKind::Other => {
                let w = n.min(MAX_HEADER_BYTES);
                (w, w)
            }
            UnitKind::Slice => (n.min(MAX_HEADER_BYTES), n.min(SLICE_HEAD_BYTES)),
        };
        let avail = window.len().saturating_sub(start).min(want);
        let mut b = if avail >= need {
            window[start..start + avail].to_vec()
        } else {
            fetch(s.offset + start as u64, need)?
        };
        if b.len() < n {
            b = trim_zeros(b);
        }
        units.push((start, b));
        head.inband |= kind == UnitKind::Param;
        if kind == UnitKind::Slice {
            break;
        }
        pos = start + n;
        if units.len() == MAX_HEAD_UNITS && pos + l <= size {
            head.units_cut = true;
        }
    }
    let skip = usize::from(
        units
            .first()
            .is_some_and(|(_, b)| b.first().is_some_and(|&f| is_aud(codec, f))),
    );
    let params = (insert && !entry.params.is_empty()).then_some(&entry.params);
    let put_params = |head: &mut Head| {
        if let Some(params) = params {
            for p in params.iter().filter(|p| !p.is_empty()) {
                head.bytes.extend_from_slice(&START_CODE);
                head.spans.push(Span {
                    conv: head.bytes.len() as u64,
                    len: p.len() as u64,
                    file: entry.config_offset,
                    inserted: true,
                });
                head.bytes.extend_from_slice(p);
            }
            head.inserted = true;
        }
    };
    for (k, (at, b)) in units.iter().enumerate() {
        if k == skip {
            put_params(&mut head);
        }
        head.bytes.extend_from_slice(&START_CODE);
        head.spans.push(Span {
            conv: head.bytes.len() as u64,
            len: b.len() as u64,
            file: s.offset + *at as u64,
            inserted: false,
        });
        head.bytes.extend_from_slice(b);
    }
    if units.len() <= skip {
        put_params(&mut head);
    }
    Ok(head)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(offset: u64, size: u32, chunk: u32) -> Sample {
        Sample {
            offset,
            size,
            dts: 0,
            cts_offset: 0,
            duration: 1,
            sync: true,
            entry: 1,
            chunk,
        }
    }

    fn no_fetch() -> impl FnMut(u64, usize) -> Result<Vec<u8>, ma_io::IoError> {
        |at, n| panic!("lecture hors fenêtre {at} + {n}")
    }

    #[test]
    fn runs_join_contiguous_samples_of_a_chunk() {
        let s = [
            sample(100, 1000, 1),
            sample(1100, 9000, 1),
            sample(10_100, 10, 1),
            sample(10_110, 10, 2),
        ];
        // Local : le 2e échantillon dépasse la fenêtre, la série s'arrête après lui.
        assert_eq!(run_end(&s, 0, false), 2);
        assert_eq!(run_end(&s, 2, false), 3);
        // Distant : tout le morceau.
        assert_eq!(run_end(&s, 0, true), 3);
        assert_eq!(run_end(&s, 3, true), 4);
        // Non contigus : séparés.
        let t = [sample(0, 10, 1), sample(20, 10, 1)];
        assert_eq!(run_end(&t, 0, true), 1);
        // Distant, gros échantillons : écart entre têtes au-delà de 64 Kio, une série par tête.
        let big = 200 << 10;
        let u = [sample(0, big, 1), sample(u64::from(big), big, 1)];
        assert_eq!(run_end(&u, 0, true), 1);
        let small = u32::try_from(REMOTE_MAX_GAP).unwrap() + 4096;
        let v = [sample(0, small, 1), sample(u64::from(small), small, 1)];
        assert_eq!(run_end(&v, 0, true), 2);
    }

    #[test]
    fn head_stops_after_the_first_slice_and_inserts_params() {
        // AUD, SEI (3 octets), IDR (2 000 octets), tranche suivante.
        let mut data = vec![0, 0, 0, 2, 0x09, 0xF0, 0, 0, 0, 3, 0x06, 1, 2];
        data.extend([0, 0, 0x07, 0xD0, 0x65]);
        data.extend(std::iter::repeat_n(0x11, 1999));
        data.extend([0, 0, 0, 2, 0x01, 0x22]);
        let s = sample(1000, u32::try_from(data.len()).unwrap(), 1);
        let entry = EntryConf {
            codec: Codec::H264,
            timescale: 90_000,
            length_size: 4,
            params: vec![vec![0x67, 7], vec![0x68, 8]],
            config_offset: 50,
            encrypted: false,
            usable: true,
            hdr: ContainerHdr::default(),
        };
        let h = head_of(Codec::H264, &s, &entry, &data, true, &mut no_fetch()).unwrap();
        assert!(h.inserted);
        let types: Vec<u8> = ma_es::units(Codec::H264, &h.bytes)
            .map(|(at, _)| h.bytes[at] & 0x1F)
            .collect();
        assert_eq!(types, [9, 7, 8, 6, 5]);
        assert_eq!(h.spans[1].file, 50);
        assert!(h.spans[1].inserted);
        // IDR : 2 000 octets (fenêtre entière disponible), offset dans le fichier.
        let idr = h.spans[4];
        assert_eq!((idr.len, idr.file), (2000, 1000 + 17));
        // Fenêtre plus courte que l'en-tête de tranche voulu : le reste est lu.
        let mut fetched = Vec::new();
        let mut fetch = |at: u64, n: usize| {
            fetched.push((at, n));
            Ok(vec![0x65; n])
        };
        let h = head_of(Codec::H264, &s, &entry, &data[..200], false, &mut fetch).unwrap();
        assert!(!h.inserted);
        assert_eq!(fetched, [(1017, SLICE_HEAD_BYTES)]);
        assert_eq!(h.spans.len(), 3);
    }

    #[test]
    fn cut_units_lose_trailing_zeros_and_mpeg2_is_copied() {
        let entry = EntryConf {
            codec: Codec::Mpeg2,
            timescale: 90_000,
            length_size: 0,
            params: Vec::new(),
            config_offset: 0,
            encrypted: false,
            usable: true,
            hdr: ContainerHdr::default(),
        };
        let data = [0, 0, 1, 0xB3, 7, 0, 0];
        let s = sample(0, 10, 1);
        let h = head_of(Codec::Mpeg2, &s, &entry, &data, true, &mut no_fetch()).unwrap();
        assert_eq!(h.bytes, [0, 0, 1, 0xB3, 7]);
        assert!(!h.inserted);
        let s = sample(0, 7, 1);
        let h = head_of(Codec::Mpeg2, &s, &entry, &data, true, &mut no_fetch()).unwrap();
        assert_eq!(h.bytes, data);
    }
}
