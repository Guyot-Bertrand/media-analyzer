//! Boîte `emsg` (ISO/IEC 23009-1 §5.10.3.3), versions 0 et 1.

use crate::cursor::Cur;

/// Octets de `message_data` gardés au plus (la longueur d'origine est [`Emsg::data_len`]).
pub const EMSG_DATA_MAX: usize = 4096;

/// Instant d'un `emsg` : décalage depuis le début du segment (version 0) ou instant absolu
/// (version 1), en `timescale`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmsgTime {
    Delta(u32),
    Absolute(u64),
}

/// Boîte `emsg`. Version inconnue (au-delà de 1) : `version` seule, champs vides et nuls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Emsg {
    /// Offset de la boîte.
    pub offset: u64,
    /// Taille de la boîte, en-tête compris (annoncée ; 0 hors d'un fichier lu).
    pub size: u64,
    pub version: u8,
    /// `scheme_id_uri` et `value` (UTF-8, octets invalides remplacés).
    pub scheme: String,
    pub value: String,
    pub timescale: u32,
    pub time: EmsgTime,
    pub duration: u32,
    pub id: u32,
    /// Début de `message_data` (au plus [`EMSG_DATA_MAX`] octets).
    pub data: Vec<u8>,
    /// Longueur de `message_data` dans la boîte (bornée à la source), saturée à 32 bits.
    pub data_len: u32,
}

/// Chaîne terminée par un octet nul ; `None` sans terminateur (le reste est consommé).
fn cstr(c: &mut Cur<'_>) -> (String, bool) {
    let rest = c.rest();
    match rest.iter().position(|&b| b == 0) {
        Some(i) => {
            let s = String::from_utf8_lossy(&rest[..i]).into_owned();
            // Revenir juste après le terminateur.
            *c = Cur::new(&rest[i + 1..]);
            (s, true)
        }
        None => (String::from_utf8_lossy(rest).into_owned(), false),
    }
}

/// `scheme_id_uri` puis `value` ; faux si l'un n'est pas terminé.
fn strings(c: &mut Cur<'_>, e: &mut Emsg) -> bool {
    let (s, t1) = cstr(c);
    e.scheme = s;
    if !t1 {
        return false;
    }
    let (v, t2) = cstr(c);
    e.value = v;
    t2
}

/// `emsg` dont les `b.len()` premiers octets de la charge (version et drapeaux compris) ont été
/// lus, sur `payload_len` présents dans la source, à l'offset `offset`. Rend aussi vrai si les
/// champs ne tiennent pas dans les octets lus alors que la boîte en a d'autres (coupe de la
/// lecture : constat à l'appelant).
pub(crate) fn parse_emsg(b: &[u8], payload_len: u64, offset: u64) -> (Emsg, bool) {
    let mut e = Emsg {
        offset,
        size: 0,
        version: 0,
        scheme: String::new(),
        value: String::new(),
        timescale: 0,
        time: EmsgTime::Delta(0),
        duration: 0,
        id: 0,
        data: Vec::new(),
        data_len: 0,
    };
    let mut c = Cur::new(b);
    let Some((version, _)) = c.full() else {
        return (e, false);
    };
    e.version = version;
    let cut = payload_len > b.len() as u64;
    let done = (|| {
        match version {
            0 => {
                if !strings(&mut c, &mut e) {
                    return None;
                }
                e.timescale = c.u32()?;
                e.time = EmsgTime::Delta(c.u32()?);
                e.duration = c.u32()?;
                e.id = c.u32()?;
            }
            1 => {
                e.timescale = c.u32()?;
                e.time = EmsgTime::Absolute(c.u64()?);
                e.duration = c.u32()?;
                e.id = c.u32()?;
                if !strings(&mut c, &mut e) {
                    return None;
                }
            }
            _ => return Some(()),
        }
        let start = b.len() - c.remaining();
        let rest = c.rest();
        e.data = rest[..rest.len().min(EMSG_DATA_MAX)].to_vec();
        e.data_len = u32::try_from(payload_len.saturating_sub(start as u64)).unwrap_or(u32::MAX);
        Some(())
    })();
    (e, done.is_none() && cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unterminated_and_unknown_versions() {
        let b = [0, 0, 0, 0, b'a', b'b'];
        let (e, cut) = parse_emsg(&b, 6, 0);
        assert_eq!((e.scheme.as_str(), cut), ("ab", false));
        let (_, cut) = parse_emsg(&b, 100, 0);
        assert!(cut);
        let (e, cut) = parse_emsg(&[2, 0, 0, 0, 1, 2], 6, 9);
        assert_eq!((e.version, e.offset, e.data_len, cut), (2, 9, 0, false));
        let (e, _) = parse_emsg(&[], 0, 0);
        assert_eq!(e.version, 0);
    }
}
