//! Turns values into bytes and back. Used for messages and saved games.
//!
//! Input comes from strangers, so reading never trusts a length.

use std::collections::BTreeMap;
use std::fmt;

use pmove::{UserCmd, Vec3};

#[derive(Debug, PartialEq, Eq)]
pub struct Malformed;

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "damaged data")
    }
}

impl std::error::Error for Malformed {}

pub type Result<T> = std::result::Result<T, Malformed>;

pub trait Wire: Sized {
    fn put(&self, out: &mut Vec<u8>);
    fn get(data: &mut &[u8]) -> Result<Self>;

    fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.put(&mut out);
        out
    }

    /// Reads a value that takes up all of the data.
    fn from_bytes(mut data: &[u8]) -> Result<Self> {
        let value = Self::get(&mut data)?;
        if data.is_empty() {
            Ok(value)
        } else {
            Err(Malformed)
        }
    }
}

pub(crate) fn take<'a>(data: &mut &'a [u8], len: usize) -> Result<&'a [u8]> {
    let (head, rest) = data.split_at_checked(len).ok_or(Malformed)?;
    *data = rest;
    Ok(head)
}

macro_rules! fixed_size {
    ($($t:ty)*) => {$(
        impl Wire for $t {
            fn put(&self, out: &mut Vec<u8>) {
                out.extend(self.to_le_bytes());
            }

            fn get(data: &mut &[u8]) -> Result<Self> {
                let bytes = take(data, size_of::<Self>())?;
                Ok(Self::from_le_bytes(bytes.try_into().expect("length was requested")))
            }
        }
    )*};
}

fixed_size!(u8 i16 u16 f32 f64 u64);

/// Seven bits per byte, because most numbers are small.
impl Wire for u32 {
    fn put(&self, out: &mut Vec<u8>) {
        let mut rest = *self;
        while rest >= 0x80 {
            out.push(rest as u8 | 0x80);
            rest >>= 7;
        }
        out.push(rest as u8);
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        let mut value = 0u32;
        for shift in (0..35).step_by(7) {
            let byte = u8::get(data)?;
            let bits = u32::from(byte & 0x7f);
            if shift == 28 && bits > 0xf {
                return Err(Malformed);
            }
            value |= bits << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(Malformed)
    }
}

/// Small negative numbers stay short, too.
impl Wire for i32 {
    fn put(&self, out: &mut Vec<u8>) {
        (((self << 1) ^ (self >> 31)) as u32).put(out);
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        let value = u32::get(data)?;
        Ok((value >> 1) as i32 ^ -((value & 1) as i32))
    }
}

impl Wire for usize {
    fn put(&self, out: &mut Vec<u8>) {
        (*self as u32).put(out);
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        Ok(u32::get(data)? as usize)
    }
}

impl Wire for bool {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        match u8::get(data)? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Malformed),
        }
    }
}

impl Wire for String {
    fn put(&self, out: &mut Vec<u8>) {
        self.len().put(out);
        out.extend(self.as_bytes());
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        let len = usize::get(data)?;
        let bytes = take(data, len)?;
        Self::from_utf8(bytes.to_vec()).map_err(|_| Malformed)
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn put(&self, out: &mut Vec<u8>) {
        self.len().put(out);
        self.iter().for_each(|value| value.put(out));
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        let len = usize::get(data)?;
        // Every value takes at least one byte.
        if len > data.len() {
            return Err(Malformed);
        }
        (0..len).map(|_| T::get(data)).collect()
    }
}

impl<K: Wire + Ord, V: Wire> Wire for BTreeMap<K, V> {
    fn put(&self, out: &mut Vec<u8>) {
        self.len().put(out);
        for (key, value) in self {
            key.put(out);
            value.put(out);
        }
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        Ok(Vec::<(K, V)>::get(data)?.into_iter().collect())
    }
}

impl<T: Wire> Wire for Option<T> {
    fn put(&self, out: &mut Vec<u8>) {
        self.is_some().put(out);
        if let Some(value) = self {
            value.put(out);
        }
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        bool::get(data)?.then(|| T::get(data)).transpose()
    }
}

impl<T: Wire, const N: usize> Wire for [T; N] {
    fn put(&self, out: &mut Vec<u8>) {
        self.iter().for_each(|value| value.put(out));
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        let values: Vec<T> = (0..N).map(|_| T::get(data)).collect::<Result<_>>()?;
        values.try_into().map_err(|_| Malformed)
    }
}

impl<A: Wire, B: Wire> Wire for (A, B) {
    fn put(&self, out: &mut Vec<u8>) {
        self.0.put(out);
        self.1.put(out);
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        Ok((A::get(data)?, B::get(data)?))
    }
}

/// Positions stay exact, because both sides compute movement from them.
impl Wire for Vec3 {
    fn put(&self, out: &mut Vec<u8>) {
        self.0.put(out);
    }

    fn get(data: &mut &[u8]) -> Result<Self> {
        let v = <[f32; 3]>::get(data)?;
        if v.iter().all(|v| v.is_finite()) {
            Ok(Self(v))
        } else {
            Err(Malformed)
        }
    }
}

#[macro_export]
macro_rules! wire_struct {
    ($name:ident { $($field:ident),* $(,)? }) => {
        impl $crate::wire::Wire for $name {
            fn put(&self, out: &mut Vec<u8>) {
                $($crate::wire::Wire::put(&self.$field, out);)*
            }

            fn get(data: &mut &[u8]) -> $crate::wire::Result<Self> {
                Ok(Self { $($field: $crate::wire::Wire::get(data)?),* })
            }
        }
    };
}

/// For enums whose variants hold at most a few unnamed values.
#[macro_export]
macro_rules! wire_enum {
    ($name:ident { $($number:literal => $variant:ident $(($($value:ident),+))?),* $(,)? }) => {
        impl $crate::wire::Wire for $name {
            fn put(&self, out: &mut Vec<u8>) {
                match self {
                    $(Self::$variant $(($($value),+))? => {
                        out.push($number);
                        $($($crate::wire::Wire::put($value, out);)+)?
                    })*
                }
            }

            fn get(data: &mut &[u8]) -> $crate::wire::Result<Self> {
                Ok(match <u8 as $crate::wire::Wire>::get(data)? {
                    $($number => Self::$variant $(($({
                        let $value = $crate::wire::Wire::get(data)?;
                        $value
                    }),+))?,)*
                    _ => return Err($crate::wire::Malformed),
                })
            }
        }
    };
}

wire_struct!(UserCmd {
    msec,
    angles,
    forward_move,
    side_move,
    up_move,
    buttons,
    impulse
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_survive_and_small_ones_are_short() {
        for value in [0, 1, 127, 128, 16384, u32::MAX] {
            assert_eq!(u32::from_bytes(&value.to_bytes()), Ok(value));
        }
        for value in [0, -1, 1, 63, -64, i32::MIN, i32::MAX] {
            assert_eq!(i32::from_bytes(&value.to_bytes()), Ok(value));
        }
        assert_eq!((-3i32).to_bytes().len(), 1);
    }

    #[test]
    fn huge_lengths_do_not_reserve_memory() {
        let mut data = u32::MAX.to_bytes();
        data.push(1);
        assert_eq!(Vec::<u8>::from_bytes(&data), Err(Malformed));
        assert_eq!(String::from_bytes(&data), Err(Malformed));
        assert_eq!(Vec3::from_bytes(&[0xff; 12]), Err(Malformed));
    }
}
