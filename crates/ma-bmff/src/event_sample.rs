//! Échantillons d'une piste d'événements `evte` (ISO/IEC 23001-18) : `emib` (instance d'un
//! message d'événement) ou `emeb` (échantillon vide).

use crate::cursor::Cur;
use crate::source::ReadError;
use crate::tree::Limits;

/// Échantillon d'événement : sa 1re boîte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventSample {
    Emib(Emib),
    Emeb,
}

/// `EventMessageInstanceBox` : décalage par rapport à l'instant de l'échantillon, durée, `id`,
/// schéma, valeur, données (entières : leur taille est celle de l'échantillon, lu par
/// l'appelant).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Emib {
    pub presentation_time_delta: i64,
    pub duration: u32,
    pub id: u32,
    pub scheme: String,
    pub value: String,
    pub data: Vec<u8>,
}

/// Chaîne terminée par un octet nul (UTF-8, octets invalides remplacés).
fn cstr(c: &mut Cur<'_>) -> Result<String, ReadError> {
    let rest = c.rest();
    let i = rest
        .iter()
        .position(|&b| b == 0)
        .ok_or(ReadError::Invalid)?;
    *c = Cur::new(&rest[i + 1..]);
    Ok(String::from_utf8_lossy(&rest[..i]).into_owned())
}

/// Boîte d'événement à l'offset 0 de `bytes` et sa taille.
pub(crate) fn one_box(bytes: &[u8]) -> Result<(EventSample, usize), ReadError> {
    let mut c = Cur::new(bytes);
    let size = c.u32().ok_or(ReadError::Eof)?;
    let kind = c.fourcc().ok_or(ReadError::Eof)?;
    let (size, header) = match size {
        0 => (bytes.len() as u64, 8u8),
        1 => (c.u64().ok_or(ReadError::Eof)?, 16),
        n => (u64::from(n), 8),
    };
    if size < u64::from(header) {
        return Err(ReadError::Invalid);
    }
    let end = usize::try_from(size).map_err(|_| ReadError::Eof)?;
    let body = bytes.get(usize::from(header)..end).ok_or(ReadError::Eof)?;
    let ev = match &kind {
        b"emeb" => EventSample::Emeb,
        b"emib" => {
            let mut c = Cur::new(body);
            c.full().ok_or(ReadError::Eof)?;
            c.u32().ok_or(ReadError::Eof)?;
            let presentation_time_delta = c.i64().ok_or(ReadError::Eof)?;
            let duration = c.u32().ok_or(ReadError::Eof)?;
            let id = c.u32().ok_or(ReadError::Eof)?;
            let scheme = cstr(&mut c)?;
            let value = cstr(&mut c)?;
            EventSample::Emib(Emib {
                presentation_time_delta,
                duration,
                id,
                scheme,
                value,
                data: c.rest().to_vec(),
            })
        }
        _ => return Err(ReadError::Invalid),
    };
    Ok((ev, end))
}

/// Boîtes d'un échantillon d'événement, dans l'ordre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventBoxes {
    /// Une ou plusieurs `emib` (événements actifs en même temps), ou une `emeb`.
    pub events: Vec<EventSample>,
    /// Liste coupée à `Limits::max_side_boxes` boîtes : l'appelant le constate
    /// (`mp4-count-limit`, genre `event-boxes`).
    pub truncated: bool,
}

/// Boîtes de l'échantillon d'événement `bytes` (ISO/IEC 23001-18 : une ou plusieurs `emib`, ou
/// une `emeb`), au plus `limits.max_side_boxes`.
///
/// # Errors
/// [`ReadError::Eof`] : échantillon vide, en-tête ou champs fixes coupés, taille au-delà de
/// l'échantillon ; [`ReadError::Invalid`] : boîte d'un autre type, taille inférieure à l'en-tête,
/// chaîne sans terminateur. Une boîte fautive fait refuser tout l'échantillon.
pub fn parse_event_sample(bytes: &[u8], limits: &Limits) -> Result<EventBoxes, ReadError> {
    let mut out = EventBoxes {
        events: Vec::new(),
        truncated: false,
    };
    let mut at = 0usize;
    loop {
        let (ev, len) = one_box(&bytes[at..])?;
        out.events.push(ev);
        at += len;
        if at >= bytes.len() {
            return Ok(out);
        }
        if out.events.len() >= limits.max_side_boxes as usize {
            out.truncated = true;
            return Ok(out);
        }
    }
}
