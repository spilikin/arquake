//! Sounds compressed with Opus, as they lie in archives.
//!
//! The usual container for Opus cannot say where a sound repeats and costs
//! more than short sounds themselves.

use std::ptr::NonNull;

use unsafe_libopus as unsafe_lib;

use crate::reader::Reader;
use crate::{Error, Result};

/// Opus always decodes to this many samples per second.
pub const RATE: u32 = 48000;
/// First bytes of a compressed sound.
pub const MAGIC: &[u8; 4] = b"OPU1";

/// Samples per packet and channel, 20 ms.
const FRAME: usize = 960;
/// The longest packet that Opus allows, 120 ms.
const MAX_FRAME: usize = 5760;
const MAX_PACKET: usize = 1275;
const NO_LOOP: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Info {
    pub channels: u16,
    /// Samples per channel.
    pub len: u32,
    pub loop_start: Option<u32>,
}

struct Encoder(NonNull<unsafe_lib::OpusEncoder>);

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: the pointer comes from `opus_encoder_create`.
        unsafe { unsafe_lib::opus_encoder_destroy(self.0.as_ptr()) };
    }
}

struct Decoder(NonNull<unsafe_lib::OpusDecoder>);

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: the pointer comes from `opus_decoder_create`.
        unsafe { unsafe_lib::opus_decoder_destroy(self.0.as_ptr()) };
    }
}

fn check(code: i32) -> Result<usize> {
    usize::try_from(code).map_err(|_| Error::invalid(format!("Opus error {code}")))
}

/// Compresses a sound at [`RATE`]. A sound that repeats should go on after its
/// end like it does when played, so that the seam stays clean.
pub fn encode<const N: usize>(
    len: u32,
    loop_start: Option<u32>,
    bits_per_second: i32,
    samples: impl Iterator<Item = [f32; N]>,
) -> Result<Vec<u8>> {
    const { assert!(N == 1 || N == 2) };
    let mut code = 0;
    // SAFETY: the pointers are valid for the duration of the calls, and the
    // requests get arguments of the types that Opus documents for them.
    let (encoder, skip) = unsafe {
        let encoder = unsafe_lib::opus_encoder_create(
            RATE as i32,
            N as i32,
            unsafe_lib::OPUS_APPLICATION_AUDIO,
            &mut code,
        );
        let encoder = Encoder(NonNull::new(encoder).ok_or(Error::invalid("no Opus encoder"))?);
        let state = encoder.0.as_ptr();
        let mut skip = 0i32;
        for code in [
            unsafe_lib::opus_encoder_ctl!(
                state,
                unsafe_lib::OPUS_SET_BITRATE_REQUEST,
                bits_per_second
            ),
            unsafe_lib::opus_encoder_ctl!(state, unsafe_lib::OPUS_SET_COMPLEXITY_REQUEST, 10),
            unsafe_lib::opus_encoder_ctl!(state, unsafe_lib::OPUS_GET_LOOKAHEAD_REQUEST, &mut skip),
        ] {
            check(code)?;
        }
        (encoder, skip as u32)
    };

    let mut out = MAGIC.to_vec();
    out.extend((N as u16).to_le_bytes());
    out.extend((skip as u16).to_le_bytes());
    out.extend(len.to_le_bytes());
    out.extend(loop_start.unwrap_or(NO_LOOP).to_le_bytes());
    let mut samples = samples.chain(std::iter::repeat([0.0; N]));
    let mut packet = [0; MAX_PACKET];
    for _ in 0..(u64::from(len) + u64::from(skip)).div_ceil(FRAME as u64) {
        let frame: Vec<[f32; N]> = samples.by_ref().take(FRAME).collect();
        // SAFETY: `frame` holds FRAME samples for each channel, and Opus writes
        // at most the given number of bytes.
        let size = check(unsafe {
            unsafe_lib::opus_encode_float(
                encoder.0.as_ptr(),
                frame.as_ptr().cast(),
                FRAME as i32,
                packet.as_mut_ptr(),
                MAX_PACKET as i32,
            )
        })?;
        out.extend((size as u16).to_le_bytes());
        out.extend(&packet[..size]);
    }
    Ok(out)
}

/// Hands out the interleaved samples piece by piece until `take` returns
/// false. Returns whether the sound was decoded to its end.
pub fn decode(data: &[u8], mut take: impl FnMut(&Info, &[f32]) -> bool) -> Result<bool> {
    let mut r = Reader::new(data);
    if &r.array::<4>()? != MAGIC {
        return Err(Error::invalid("not a compressed sound"));
    }
    let channels = r.u16()?;
    let skip = r.u16()?;
    let len = r.u32()?;
    let loop_start = Some(r.u32()?).filter(|&start| start < len);
    if !(1..=2).contains(&channels) {
        return Err(Error::invalid("compressed sound with too many channels"));
    }
    let info = Info {
        channels,
        len,
        loop_start,
    };
    let channels = usize::from(channels);
    let mut code = 0;
    // SAFETY: rate and number of channels are among those that Opus allows.
    let decoder =
        unsafe { unsafe_lib::opus_decoder_create(RATE as i32, channels as i32, &mut code) };
    let decoder = Decoder(NonNull::new(decoder).ok_or(Error::invalid("no Opus decoder"))?);
    let mut skip = usize::from(skip) * channels;
    let mut left = len as usize * channels;
    let mut out = vec![0.0; MAX_FRAME * channels];
    while left > 0 {
        let size = r.u16()?;
        let packet = r.bytes(size.into())?;
        if packet.is_empty() {
            return Err(Error::invalid("compressed sound with a gap"));
        }
        // SAFETY: Opus reads the packet within its length and writes at most
        // MAX_FRAME samples for each channel.
        let count = check(unsafe {
            unsafe_lib::opus_decode_float(
                &mut *decoder.0.as_ptr(),
                packet.as_ptr(),
                packet.len() as i32,
                out.as_mut_ptr(),
                MAX_FRAME as i32,
                0,
            )
        })?;
        let samples = &out[..count * channels];
        let samples = &samples[skip.min(samples.len())..];
        skip -= count * channels - samples.len();
        let samples = &samples[..left.min(samples.len())];
        left -= samples.len();
        if !samples.is_empty() && !take(&info, samples) {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(i: u32) -> f32 {
        (i as f32 / RATE as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5
    }

    #[test]
    fn sounds_keep_length_position_and_shape() {
        for len in [1, 959, 960, 5000, 48000] {
            let frames = (0..).map(|i| [wave(i), -wave(i)]);
            let data = encode(len, Some(len / 2), 96000, frames).unwrap();
            let mut out = Vec::new();
            let is_complete = decode(&data, |info, samples| {
                assert_eq!((info.len, info.loop_start), (len, Some(len / 2)));
                out.extend_from_slice(samples);
                true
            });
            assert!(is_complete.unwrap());
            assert_eq!(out.len(), len as usize * 2);
            for (i, frame) in out.as_chunks::<2>().0.iter().enumerate().skip(480) {
                let exact = wave(i as u32);
                assert!((frame[0] - exact).abs() < 0.05, "{len}, {i}: {}", frame[0]);
                assert!((frame[1] + exact).abs() < 0.05, "{len}, {i}: {}", frame[1]);
            }
        }
    }

    #[test]
    fn damaged_sounds_never_panic() {
        let good = encode(2000, None, 64000, (0..).map(|i| [wave(i)])).unwrap();
        for at in 0..good.len() {
            let _ = decode(&good[..at], |_, _| true);
            for value in [0, 1, 0x7f, 0xff] {
                let mut bad = good.clone();
                bad[at] = value;
                let _ = decode(&bad, |_, _| true);
            }
        }
    }
}
