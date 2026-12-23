//! Échantillons d'une piste d'événements `evte` (ISO/IEC 23001-18) : `emib` (instance d'un
//! message d'événement) ou `emeb` (échantillon vide).

use crate::cursor::Cur;
use crate::source::ReadError;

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

/// Échantillon d'événement `bytes` : sa 1re boîte, `emib` ou `emeb`.
///
/// # Errors
/// [`ReadError::Eof`] : en-tête ou champs fixes coupés, taille au-delà de l'échantillon ;
/// [`ReadError::Invalid`] : boîte d'un autre type, taille inférieure à l'en-tête, chaîne sans
/// terminateur.
pub fn parse_event_sample(bytes: &[u8]) -> Result<EventSample, ReadError> {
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
    match &kind {
        b"emeb" => Ok(EventSample::Emeb),
        b"emib" => {
            let mut c = Cur::new(body);
            c.full().ok_or(ReadError::Eof)?;
            c.u32().ok_or(ReadError::Eof)?;
            let presentation_time_delta = c.i64().ok_or(ReadError::Eof)?;
            let duration = c.u32().ok_or(ReadError::Eof)?;
            let id = c.u32().ok_or(ReadError::Eof)?;
            let scheme = cstr(&mut c)?;
            let value = cstr(&mut c)?;
            Ok(EventSample::Emib(Emib {
                presentation_time_delta,
                duration,
                id,
                scheme,
                value,
                data: c.rest().to_vec(),
            }))
        }
        _ => Err(ReadError::Invalid),
    }
}
