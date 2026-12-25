use crate::{Error, Result};

/// Little-endian cursor over a byte slice.
#[derive(Clone)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    pub fn remaining(&self) -> usize {
        self.data.len()
    }

    pub fn bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let (head, rest) = self
            .data
            .split_at_checked(len)
            .ok_or_else(|| Error::invalid("unexpected end of data"))?;
        self.data = rest;
        Ok(head)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.bytes(N)?.try_into().expect("length was requested"))
    }

    pub fn u16(&mut self) -> Result<u16> {
        self.array().map(u16::from_le_bytes)
    }
    pub fn i16(&mut self) -> Result<i16> {
        self.array().map(i16::from_le_bytes)
    }
    pub fn u32(&mut self) -> Result<u32> {
        self.array().map(u32::from_le_bytes)
    }
    pub fn i32(&mut self) -> Result<i32> {
        self.array().map(i32::from_le_bytes)
    }

    pub fn f32(&mut self) -> Result<f32> {
        let value = f32::from_le_bytes(self.array()?);
        if value.is_finite() {
            Ok(value)
        } else {
            Err(Error::invalid("number is not finite"))
        }
    }

    pub fn vec3(&mut self) -> Result<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    /// Fixed-size, zero-padded name.
    pub fn name<const N: usize>(&mut self) -> Result<String> {
        let raw = self.array::<N>()?;
        let len = raw.iter().position(|&b| b == 0).unwrap_or(N);
        Ok(latin1(&raw[..len]).to_ascii_lowercase())
    }
}

/// `data[offset..offset + len]` with signed values straight from a file.
pub(crate) fn slice(data: &[u8], offset: i32, len: i32) -> Result<&[u8]> {
    let range = || {
        let start = usize::try_from(offset).ok()?;
        data.get(start..start.checked_add(usize::try_from(len).ok()?)?)
    };
    range().ok_or_else(|| Error::invalid("section lies outside the file"))
}

pub(crate) fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}
