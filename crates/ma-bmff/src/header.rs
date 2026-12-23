//! En-tête d'une boîte : taille compacte, `largesize`, taille 0 « jusqu'à la fin », `uuid`.

use crate::source::{ByteSource, ReadError};

/// Code de quatre caractères (type de boîte, marque, format d'entrée).
pub type FourCc = [u8; 4];

/// En-tête d'une boîte tel qu'écrit, avec sa position.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BoxHeader {
    pub kind: FourCc,
    /// Type étendu d'une boîte `uuid`.
    pub uuid: Option<[u8; 16]>,
    /// Offset du premier octet de la boîte (en-tête compris).
    pub offset: u64,
    /// Longueur de l'en-tête : 8, 16 (`largesize`), plus 16 pour `uuid` ; 0 pour un reste
    /// d'octets sans en-tête lisible ([`crate::BoxState::Invalid`]).
    pub header_len: u8,
    /// Taille totale, en-tête compris : la taille annoncée, ou, pour une taille 0, la distance
    /// jusqu'à la fin demandée (`to_end`). Peut être inférieure à `header_len` (taille
    /// invalide) ou dépasser la source.
    pub size: u64,
    /// Taille 0 : la boîte s'étend jusqu'à la fin du fichier (ou de la plage lue).
    pub to_end: bool,
    /// Taille sur 64 bits (`size` = 1 suivi de `largesize`).
    pub large: bool,
}

impl BoxHeader {
    /// Fin de la boîte (exclue), saturée.
    #[must_use]
    pub fn end(&self) -> u64 {
        self.offset.saturating_add(self.size)
    }

    /// Plage de la charge (après l'en-tête). Vide si la taille est inférieure à l'en-tête.
    #[must_use]
    pub fn payload(&self) -> std::ops::Range<u64> {
        let end = self.end();
        let start = self
            .offset
            .saturating_add(u64::from(self.header_len))
            .min(end);
        start..end
    }

    /// Taille inférieure à l'en-tête (hors taille 0, résolue jusqu'à la fin).
    #[must_use]
    pub fn size_invalid(&self) -> bool {
        self.size < u64::from(self.header_len)
    }
}

/// Lecture d'un en-tête à `offset`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HeaderRead {
    /// `offset` atteint `end` : plus de boîte.
    End,
    /// En-tête incomplet : il demande `needed` octets, la source n'en a que `available` ; type
    /// lu s'il y a au moins 8 octets.
    Short {
        needed: u8,
        available: u64,
        kind: Option<FourCc>,
    },
    Header(BoxHeader),
}

pub(crate) fn be_u32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn be_u64(b: &[u8]) -> u64 {
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// En-tête à `offset`, la boîte étant contenue (en principe) avant `end` : une taille 0 s'étend
/// jusqu'à `end`. L'en-tête est lu dans la source même s'il dépasse `end` (la boîte déborde
/// alors de son parent : à l'appelant de le constater).
pub(crate) fn parse_header(
    src: &dyn ByteSource,
    offset: u64,
    end: u64,
) -> Result<HeaderRead, ReadError> {
    if offset >= end {
        return Ok(HeaderRead::End);
    }
    let available = src.len().saturating_sub(offset);
    if available < 8 {
        return Ok(HeaderRead::Short {
            needed: 8,
            available,
            kind: None,
        });
    }
    let mut head = [0u8; 8];
    src.read_at(offset, &mut head)?;
    let size32 = be_u32(&head);
    let kind: FourCc = [head[4], head[5], head[6], head[7]];
    let short = |needed: u8| HeaderRead::Short {
        needed,
        available,
        kind: Some(kind),
    };
    let large = size32 == 1;
    let mut header_len: u8 = 8;
    let mut size = u64::from(size32);
    if large {
        if available < 16 {
            return Ok(short(16));
        }
        let mut b = [0u8; 8];
        src.read_at(offset.saturating_add(8), &mut b)?;
        size = be_u64(&b);
        header_len = 16;
    }
    let mut uuid = None;
    if kind == *b"uuid" {
        let needed = header_len + 16;
        if size32 != 0 && size < u64::from(needed) {
            // Taille annoncée trop petite pour le type étendu : taille invalide, sans le lire.
            return Ok(HeaderRead::Header(BoxHeader {
                kind,
                uuid: None,
                offset,
                header_len: needed,
                size,
                to_end: false,
                large,
            }));
        }
        if available < u64::from(needed) {
            return Ok(short(needed));
        }
        let mut u = [0u8; 16];
        src.read_at(offset.saturating_add(u64::from(header_len)), &mut u)?;
        uuid = Some(u);
        header_len = needed;
    }
    let to_end = size32 == 0;
    if to_end {
        size = end - offset;
    }
    Ok(HeaderRead::Header(BoxHeader {
        kind,
        uuid,
        offset,
        header_len,
        size,
        to_end,
        large,
    }))
}

/// En-tête de la boîte à `offset`, contenue (en principe) avant `end` : une taille 0 s'étend
/// jusqu'à `end`. `None` si `offset` atteint `end` ou si la source n'a pas l'en-tête entier.
/// La taille est celle annoncée : elle peut dépasser `end` ou la source, ou être inférieure à
/// l'en-tête ([`BoxHeader::size_invalid`]).
pub fn read_header(
    src: &dyn ByteSource,
    offset: u64,
    end: u64,
) -> Result<Option<BoxHeader>, ReadError> {
    Ok(match parse_header(src, offset, end)? {
        HeaderRead::Header(h) => Some(h),
        HeaderRead::End | HeaderRead::Short { .. } => None,
    })
}
