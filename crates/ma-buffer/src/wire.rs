//! Écriture d'un état en octets, et sa lecture : entiers petit-boutistes, dans l'ordre des champs.
//!
//! L'appelant des modèles y range son propre état à côté des leurs, avec les mêmes garanties.

use std::collections::VecDeque;

use ma_core::UnjudgedWhy;

/// Valeur qui s'écrit dans un état, et s'y relit.
pub trait Wire: Sized {
    fn put(&self, out: &mut Vec<u8>);
    /// `None` : octets qui manquent, ou qui ne sont pas une telle valeur.
    fn get(from: &mut &[u8]) -> Option<Self>;
}

macro_rules! number {
    ($($t:ty),*) => {$(
        impl Wire for $t {
            fn put(&self, out: &mut Vec<u8>) {
                out.extend(self.to_le_bytes());
            }
            fn get(from: &mut &[u8]) -> Option<$t> {
                let (n, rest) = from.split_first_chunk()?;
                *from = rest;
                Some(<$t>::from_le_bytes(*n))
            }
        }
    )*};
}
number!(u8, u16, i32, u32, u64, i64, i128);

impl Wire for usize {
    fn put(&self, out: &mut Vec<u8>) {
        (*self as u64).put(out);
    }

    fn get(from: &mut &[u8]) -> Option<usize> {
        usize::try_from(u64::get(from)?).ok()
    }
}

impl Wire for bool {
    fn put(&self, out: &mut Vec<u8>) {
        out.push((*self).into());
    }

    fn get(from: &mut &[u8]) -> Option<bool> {
        Some(u8::get(from)? != 0)
    }
}

impl Wire for UnjudgedWhy {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(*self as u8);
    }

    fn get(from: &mut &[u8]) -> Option<UnjudgedWhy> {
        UnjudgedWhy::ALL.get(usize::from(u8::get(from)?)).copied()
    }
}

impl<T: Wire> Wire for Option<T> {
    fn put(&self, out: &mut Vec<u8>) {
        self.is_some().put(out);
        if let Some(v) = self {
            v.put(out);
        }
    }

    fn get(from: &mut &[u8]) -> Option<Option<T>> {
        Some(if bool::get(from)? {
            Some(T::get(from)?)
        } else {
            None
        })
    }
}

impl<A: Wire, B: Wire> Wire for (A, B) {
    fn put(&self, out: &mut Vec<u8>) {
        self.0.put(out);
        self.1.put(out);
    }

    fn get(from: &mut &[u8]) -> Option<(A, B)> {
        Some((A::get(from)?, B::get(from)?))
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn put(&self, out: &mut Vec<u8>) {
        (self.len() as u64).put(out);
        for v in self {
            v.put(out);
        }
    }

    fn get(from: &mut &[u8]) -> Option<Vec<T>> {
        <VecDeque<T> as Wire>::get(from).map(Vec::from)
    }
}

impl<T: Wire> Wire for VecDeque<T> {
    fn put(&self, out: &mut Vec<u8>) {
        (self.len() as u64).put(out);
        for v in self {
            v.put(out);
        }
    }

    // Une longueur fausse s'arrête à la fin des octets : rien n'est réservé d'avance.
    fn get(from: &mut &[u8]) -> Option<VecDeque<T>> {
        let n = u64::get(from)?;
        (0..n).map(|_| T::get(from)).collect()
    }
}

/// [`Wire`] d'une structure : champs dans l'ordre donné ; en oublier un ne compile pas.
#[macro_export]
#[doc(hidden)]
macro_rules! __wire {
    ($t:ident { $($f:ident),* $(,)? }) => {
        impl $crate::wire::Wire for $t {
            fn put(&self, out: &mut Vec<u8>) {
                let $t { $($f),* } = self;
                $($f.put(out);)*
            }
            fn get(from: &mut &[u8]) -> Option<$t> {
                Some($t { $($f: $crate::wire::Wire::get(from)?),* })
            }
        }
    };
}
pub use crate::__wire as wire;

/// Somme FNV-1a : tout octet changé la change.
fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// État écrit par `put`, avec sa version et sa somme.
#[must_use]
pub fn seal(version: u32, put: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut out = Vec::new();
    version.put(&mut out);
    put(&mut out);
    checksum(&out).put(&mut out);
    out
}

/// Octets de l'état, si [`seal`] les a écrits avec cette version et qu'ils sont intacts.
#[must_use]
pub fn open(version: u32, b: &[u8]) -> Option<&[u8]> {
    let (mut body, sum) = b.split_last_chunk::<8>()?;
    if checksum(body) != u64::from_le_bytes(*sum) || u32::get(&mut body)? != version {
        return None;
    }
    Some(body)
}
