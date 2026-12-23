//! Chemin d'une boîte dans l'arbre : types et rangs depuis le premier niveau.

use std::fmt;

use crate::header::FourCc;

/// Chemin d'une boîte : `(type, rang parmi les sœurs de même type)` depuis le premier niveau.
/// Affiché « `moov/trak[1]/mdia/minf/stbl/stsz` » (rang entre crochets quand il est non nul).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct BoxPath(pub Vec<(FourCc, u32)>);

/// Écrit un code de quatre caractères : octets imprimables en Latin-1 (« ©nam »), les autres en
/// `\xNN`.
pub fn write_fourcc(f: &mut impl fmt::Write, k: FourCc) -> fmt::Result {
    for b in k {
        if (0x20..0x7f).contains(&b) || b >= 0xa0 {
            f.write_char(char::from(b))?;
        } else {
            write!(f, "\\x{b:02x}")?;
        }
    }
    Ok(())
}

/// Code de quatre caractères en texte (voir [`write_fourcc`]).
#[must_use]
pub fn fourcc_text(k: FourCc) -> String {
    let mut s = String::with_capacity(4);
    let _ = write_fourcc(&mut s, k);
    s
}

impl fmt::Display for BoxPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, (k, rank)) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str("/")?;
            }
            write_fourcc(f, *k)?;
            if *rank > 0 {
                write!(f, "[{rank}]")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_ranks_and_unprintable_bytes() {
        let p = BoxPath(vec![
            (*b"moov", 0),
            (*b"trak", 1),
            ([0xa9, b'n', b'a', b'm'], 0),
        ]);
        assert_eq!(p.to_string(), "moov/trak[1]/©nam");
        assert_eq!(fourcc_text([0, b'a', 0x7f, b'b']), "\\x00a\\x7fb");
        assert_eq!(BoxPath::default().to_string(), "");
    }
}
