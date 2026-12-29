//! Écriture d'un état en octets, et sa lecture : champs dans l'ordre, entiers de longueur variable (7 bits par
//! octet, les plus faibles d'abord ; signés en zigzag).
//!
//! L'appelant des modèles y range son propre état à côté des leurs, avec les mêmes garanties.

use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};

use ma_core::UnjudgedWhy;

/// Valeur qui s'écrit dans un état, et s'y relit.
pub trait Wire: Sized {
    fn put(&self, out: &mut Vec<u8>);
    /// `None` : octets qui manquent, ou qui ne sont pas une telle valeur.
    fn get(from: &mut &[u8]) -> Option<Self>;
}

impl Wire for u128 {
    fn put(&self, out: &mut Vec<u8>) {
        let mut v = *self;
        while v >= 0x80 {
            out.push(v.to_le_bytes()[0] | 0x80);
            v >>= 7;
        }
        out.push(v.to_le_bytes()[0]);
    }

    fn get(from: &mut &[u8]) -> Option<u128> {
        let mut v = 0;
        for shift in (0..u128::BITS).step_by(7) {
            let b = u8::get(from)?;
            let bits = u128::from(b & 0x7F);
            if bits.leading_zeros() < shift {
                return None;
            }
            v |= bits << shift;
            if b < 0x80 {
                return Some(v);
            }
        }
        None
    }
}

impl Wire for i128 {
    fn put(&self, out: &mut Vec<u8>) {
        ((self << 1) ^ (self >> 127)).cast_unsigned().put(out);
    }

    fn get(from: &mut &[u8]) -> Option<i128> {
        let v = u128::get(from)?;
        Some((v >> 1).cast_signed() ^ -(v & 1).cast_signed())
    }
}

impl Wire for u8 {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(*self);
    }

    fn get(from: &mut &[u8]) -> Option<u8> {
        let (&b, rest) = from.split_first()?;
        *from = rest;
        Some(b)
    }
}

macro_rules! number {
    ($($t:ty as $wide:ty),*) => {$(
        impl Wire for $t {
            fn put(&self, out: &mut Vec<u8>) {
                <$wide>::from(*self).put(out);
            }
            fn get(from: &mut &[u8]) -> Option<$t> {
                <$t>::try_from(<$wide>::get(from)?).ok()
            }
        }
    )*};
}
number!(
    u16 as u128,
    u32 as u128,
    u64 as u128,
    i32 as i128,
    i64 as i128
);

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

/// Valeur d'une suite, écrite d'après celle d'avant.
pub(crate) trait Follow: Sized {
    fn put_after(&self, before: Option<&Self>, out: &mut Vec<u8>);
    fn get_after(before: Option<&Self>, from: &mut &[u8]) -> Option<Self>;
}

/// File dont les voisins se ressemblent : quelques octets par valeur.
#[derive(Debug, Clone)]
pub(crate) struct Run<T>(VecDeque<T>);

impl<T> Default for Run<T> {
    fn default() -> Run<T> {
        Run(VecDeque::new())
    }
}

impl<T> Deref for Run<T> {
    type Target = VecDeque<T>;

    fn deref(&self) -> &VecDeque<T> {
        &self.0
    }
}

impl<T> DerefMut for Run<T> {
    fn deref_mut(&mut self) -> &mut VecDeque<T> {
        &mut self.0
    }
}

impl<T: Follow> Wire for Run<T> {
    fn put(&self, out: &mut Vec<u8>) {
        self.0.len().put(out);
        let mut before = None;
        for v in &self.0 {
            v.put_after(before, out);
            before = Some(v);
        }
    }

    fn get(from: &mut &[u8]) -> Option<Run<T>> {
        let n = usize::get(from)?;
        let mut all = VecDeque::new();
        for _ in 0..n {
            all.push_back(T::get_after(all.back(), from)?);
        }
        Some(Run(all))
    }
}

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
    let sum = checksum(&out);
    out.extend(sum.to_le_bytes());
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

#[cfg(test)]
mod tests {
    use super::*;

    fn same<T: Wire + PartialEq + std::fmt::Debug>(v: T) {
        let mut out = Vec::new();
        v.put(&mut out);
        let mut from = &out[..];
        assert_eq!((T::get(&mut from), from.len()), (Some(v), 0), "{out:x?}");
        // Coupé, il ne se lit pas.
        assert_eq!(T::get(&mut &out[..out.len() - 1]), None);
    }

    #[test]
    fn numbers_come_back() {
        for bit in 0..127 {
            for near in [-1, 0, 1] {
                same((1_i128 << bit) + near);
                same(-(1_i128 << bit) - near);
            }
        }
        same(i128::MIN);
        same(i128::MAX);
        same(u128::MAX);
        same(i64::MIN);
        same(i64::MAX);
        same(u64::MAX);
        same(u32::MAX);
        same(i32::MIN);
        same(u16::MAX);
        // Trop grand pour son type, ou pour 128 bits.
        assert_eq!(u32::get(&mut &[0xFF, 0xFF, 0xFF, 0xFF, 0x1F][..]), None);
        assert_eq!(u128::get(&mut &[0xFF; 19][..]), None);
    }
}
