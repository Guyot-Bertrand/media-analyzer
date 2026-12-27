//! Durée affichée d'une image, en trames : charge `pic_timing` relevée au passage, puis lue avec le
//! SPS de la 1re tranche, seul à dire si elle porte `pic_struct` et où.

/// `payloadType` de `pic_timing` (H.264 §D.1.3, H.265 §D.2.3).
const PIC_TIMING: u32 = 1;
/// Octets de charge gardés : en H.264, deux délais d'au plus 32 bits précèdent `pic_struct`.
const HEAD: usize = 9;
const HEAD_BITS: u32 = 72;

/// Début de la 1re charge `pic_timing` d'une AU.
#[derive(Clone, Copy)]
pub(crate) struct PicTiming {
    /// Les `HEAD` premiers octets de la charge, complétés de zéros, en gros-boutiste.
    head: u128,
    bits: u32,
}

impl PicTiming {
    /// Cherche la charge parmi les messages d'une SEI désemballée, en-tête de NAL exclu.
    pub(crate) fn find(mut messages: &[u8]) -> Option<PicTiming> {
        loop {
            let ty = ff_coded(&mut messages)?;
            let size = usize::try_from(ff_coded(&mut messages)?).ok()?;
            let (payload, rest) = messages.split_at_checked(size)?;
            if ty == PIC_TIMING {
                let kept = &payload[..size.min(HEAD)];
                let head = (0..HEAD).fold(0, |v, i| {
                    v << 8 | u128::from(kept.get(i).copied().unwrap_or(0))
                });
                return Some(PicTiming {
                    head,
                    bits: u32::try_from(8 * kept.len()).unwrap_or(0),
                });
            }
            messages = rest;
        }
    }

    /// `pic_struct`, au bit `at` de la charge ; `None` si elle est trop courte.
    pub(crate) fn pic_struct(self, at: u32) -> Option<u8> {
        if at + 4 > self.bits {
            return None;
        }
        u8::try_from((self.head >> (HEAD_BITS - 4 - at)) & 0xF).ok()
    }
}

/// Valeur codée par octets 0xFF cumulés, puis un dernier octet ; `None` en fin de données.
fn ff_coded(data: &mut &[u8]) -> Option<u32> {
    let mut v = 0u32;
    loop {
        let (&b, rest) = data.split_first()?;
        *data = rest;
        v = v.saturating_add(u32::from(b));
        if b != 0xFF {
            return Some(v);
        }
    }
}

/// Trames affichées d'une image entière : H.264 tables D-1 et E-6, H.265 table D.2. 0 (inconnu)
/// pour une valeur réservée ou propre à un champ seul.
pub(crate) fn frame_fields(pic_struct: u8) -> u8 {
    match pic_struct {
        0 | 3 | 4 => 2,
        5 | 6 => 3,
        7 => 4,
        8 => 6,
        _ => 0,
    }
}
