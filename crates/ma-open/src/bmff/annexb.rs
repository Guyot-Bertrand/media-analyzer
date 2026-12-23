//! Échantillon MP4 à longueur préfixée converti en Annex B (codes de début), jeux de paramètres
//! de l'entrée d'échantillon insérés devant un point d'accès.
//!
//! Les jeux insérés (VPS, SPS, PPS d'`avcC`/`hvcC`) se placent après une unité AUD de tête
//! (H.264 type 9, HEVC type 35), qui doit rester la 1re unité de l'AU, sinon au début. Chaque
//! unité reçoit un code de début de 4 octets (`00 00 00 01`). MPEG-2 (`length_size` 0) : recopie
//! telle quelle.

use std::ops::Range;

use ma_core::Codec;

/// Code de début écrit devant chaque unité.
pub(crate) const START_CODE: [u8; 4] = [0, 0, 0, 1];

/// Échec d'une conversion en Annex B.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnexBError {
    /// Taille du préfixe de longueur autre que 1, 2 ou 4 (0 : MPEG-2, recopie).
    BadLengthSize(u8),
    /// Longueur d'unité qui dépasse l'échantillon : préfixe à l'octet `at` de l'échantillon.
    BadLength { at: usize },
}

impl std::fmt::Display for AnnexBError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AnnexBError::BadLengthSize(n) => write!(f, "taille de préfixe de longueur {n}"),
            AnnexBError::BadLength { at } => {
                write!(f, "longueur d'unité hors de l'échantillon ({at})")
            }
        }
    }
}

impl std::error::Error for AnnexBError {}

/// Type d'une unité d'accès en tête d'AU (AUD) pour `codec`, d'après son 1er octet.
pub(crate) fn is_aud(codec: Codec, first: u8) -> bool {
    match codec {
        Codec::H264 => first & 0x1F == 9,
        Codec::Hevc => (first >> 1) & 0x3F == 35,
        Codec::Mpeg2 => false,
    }
}

/// Longueur à l'octet `at` de `b`, sur `n` octets (gros-boutiste) ; `None` hors de `b`.
pub(crate) fn read_len(b: &[u8], at: usize, n: u8) -> Option<usize> {
    let bytes = b.get(at..at.checked_add(usize::from(n))?)?;
    Some(
        bytes
            .iter()
            .fold(0usize, |acc, &x| (acc << 8) | usize::from(x)),
    )
}

/// Échantillon à longueur préfixée (1, 2 ou 4 octets) en Annex B ajouté à `out` ; `params`
/// (VPS, SPS, PPS de l'entrée) écrits devant si `Some`, après une AUD de tête. MPEG-2 :
/// recopie telle quelle (`length_size` 0).
///
/// # Errors
/// [`AnnexBError::BadLengthSize`] pour une taille de préfixe autre que 0, 1, 2 ou 4 ;
/// [`AnnexBError::BadLength`] pour une longueur qui dépasse l'échantillon (rien n'est alors
/// ajouté à `out`).
pub fn to_annex_b(
    sample: &[u8],
    length_size: u8,
    params: Option<&[Vec<u8>]>,
    out: &mut Vec<u8>,
) -> Result<(), AnnexBError> {
    // Le codec ne sert qu'à reconnaître l'AUD de tête : H.264 et HEVC ont des types distincts,
    // les deux sont essayés (un type 9 H.264 n'est pas un premier octet HEVC valide d'AUD).
    convert(sample, length_size, params, None, out).map(|_| ())
}

/// [`to_annex_b`] avec le codec (AUD de tête de ce codec seulement) ; rend la plage de `out`
/// occupée par les jeux insérés (`None` sans insertion).
pub(crate) fn to_annex_b_with(
    codec: Codec,
    sample: &[u8],
    length_size: u8,
    params: Option<&[Vec<u8>]>,
    out: &mut Vec<u8>,
) -> Result<Option<Range<usize>>, AnnexBError> {
    convert(sample, length_size, params, Some(codec), out)
}

fn convert(
    sample: &[u8],
    length_size: u8,
    params: Option<&[Vec<u8>]>,
    codec: Option<Codec>,
    out: &mut Vec<u8>,
) -> Result<Option<Range<usize>>, AnnexBError> {
    if length_size == 0 {
        out.extend_from_slice(sample);
        return Ok(None);
    }
    if !matches!(length_size, 1 | 2 | 4) {
        return Err(AnnexBError::BadLengthSize(length_size));
    }
    let n = usize::from(length_size);
    // Contrôle des longueurs avant toute écriture : une erreur ne laisse rien dans `out`.
    let mut units = Vec::new();
    let mut at = 0;
    while at < sample.len() {
        let len = read_len(sample, at, length_size).ok_or(AnnexBError::BadLength { at })?;
        let start = at + n;
        let end = start
            .checked_add(len)
            .filter(|&e| e <= sample.len())
            .ok_or(AnnexBError::BadLength { at })?;
        // Unité vide (bourrage) : sautée.
        if end > start {
            units.push(start..end);
        }
        at = end;
    }
    let aud = |u: &Range<usize>| {
        sample.get(u.start).is_some_and(|&b| match codec {
            Some(c) => is_aud(c, b),
            None => is_aud(Codec::H264, b) || is_aud(Codec::Hevc, b),
        })
    };
    let skip = usize::from(units.first().is_some_and(aud));
    let mut inserted = None;
    for (k, u) in units.iter().enumerate() {
        if k == skip {
            inserted = insert(params, out);
        }
        out.extend_from_slice(&START_CODE);
        out.extend_from_slice(&sample[u.clone()]);
    }
    if units.len() <= skip {
        inserted = insert(params, out);
    }
    Ok(inserted)
}

/// Jeux `params` écrits dans `out` (unités vides ignorées) ; plage occupée.
fn insert(params: Option<&[Vec<u8>]>, out: &mut Vec<u8>) -> Option<Range<usize>> {
    let params = params?;
    let start = out.len();
    for p in params.iter().filter(|p| !p.is_empty()) {
        out.extend_from_slice(&START_CODE);
        out.extend_from_slice(p);
    }
    (out.len() > start).then_some(start..out.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_prefixed_units_become_start_codes() {
        for (n, sample) in [
            (1u8, vec![2, 0x65, 0xAA, 1, 0x41]),
            (2, vec![0, 2, 0x65, 0xAA, 0, 1, 0x41]),
            (4, vec![0, 0, 0, 2, 0x65, 0xAA, 0, 0, 0, 1, 0x41]),
        ] {
            let mut out = Vec::new();
            to_annex_b(&sample, n, None, &mut out).unwrap();
            assert_eq!(out, [0, 0, 0, 1, 0x65, 0xAA, 0, 0, 0, 1, 0x41]);
        }
    }

    #[test]
    fn params_go_after_a_leading_aud() {
        let params = vec![vec![0x67, 1], vec![0x68, 2]];
        let mut out = Vec::new();
        // AUD (9) puis IDR (5).
        let r = to_annex_b_with(
            Codec::H264,
            &[0, 2, 0x09, 0xF0, 0, 2, 0x65, 0x88],
            2,
            Some(&params),
            &mut out,
        )
        .unwrap();
        assert_eq!(
            out,
            [
                0, 0, 0, 1, 0x09, 0xF0, 0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2, 0, 0, 0, 1, 0x65,
                0x88
            ]
        );
        assert_eq!(r, Some(6..18));
        // Sans AUD : au début.
        out.clear();
        let r = to_annex_b_with(Codec::H264, &[1, 0x65], 1, Some(&params), &mut out).unwrap();
        assert_eq!(r, Some(0..12));
        assert_eq!(&out[12..], [0, 0, 0, 1, 0x65]);
        // Échantillon vide : les jeux seuls.
        out.clear();
        assert_eq!(
            to_annex_b_with(Codec::H264, &[], 4, Some(&params), &mut out).unwrap(),
            Some(0..12)
        );
    }

    #[test]
    fn bad_lengths_are_refused_without_output() {
        let mut out = vec![7];
        assert_eq!(
            to_annex_b(&[0, 5, 1, 2], 2, None, &mut out),
            Err(AnnexBError::BadLength { at: 0 })
        );
        assert_eq!(
            to_annex_b(&[1, 0x65, 5], 1, None, &mut out),
            Err(AnnexBError::BadLength { at: 2 })
        );
        assert_eq!(
            to_annex_b(&[1, 0x65], 3, None, &mut out),
            Err(AnnexBError::BadLengthSize(3))
        );
        assert_eq!(out, [7]);
        // MPEG-2 : recopie.
        to_annex_b(&[0, 0, 1, 0xB3], 0, Some(&[vec![1]]), &mut out).unwrap();
        assert_eq!(out, [7, 0, 0, 1, 0xB3]);
    }
}
