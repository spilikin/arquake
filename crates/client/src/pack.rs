//! Writes the whole game into one small file.
//!
//! Maps, models and pictures stay as they are, bit for bit. Music and the
//! sounds of the rerelease are compressed with losses that are hard to hear.
//! What the game never reads is left out.

use std::error::Error;
use std::f64::consts::PI;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use formats::{GameFiles, Sound, in_parallel, opus, write_archive};
use sound::decode_music;

const MUSIC_BITS: i32 = 96_000;
const SOUND_BITS: i32 = 64_000;
/// The original sounds have lower rates. They are small already, and their
/// rough character comes from the way the mixer stretches them.
const MIN_RATE: u32 = 32_000;

type Failure = Box<dyn Error + Send + Sync>;

/// Packs the game in `dir` into the new file `target`.
pub fn pack(dir: &Path, target: &Path) -> Result<(), Box<dyn Error>> {
    if target.exists() {
        return Err(format!("{} exists already", target.display()).into());
    }
    let files = GameFiles::open(dir).map_err(|e| format!("no Quake in {}: {e}", dir.display()))?;
    let mut names = files.names()?;
    names.retain(|name| is_needed(name));
    println!("packing {} files from {}", names.len(), dir.display());
    let data = pack_files(&files, &names).map_err(|e| e as Box<dyn Error>)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    if let Err(e) = file.write_all(&data) {
        fs::remove_file(target)?;
        return Err(e.into());
    }
    println!("{}: {:.1} MB", target.display(), data.len() as f64 / 1e6);
    Ok(())
}

/// Whether the game reads this file.
pub fn is_needed(name: &str) -> bool {
    const FILES: [&str; 4] = [
        "gfx.wad",
        "localization/loc_english.txt",
        "progs.dat",
        "qwprogs.dat",
    ];
    const KINDS: [(&str, &[&str]); 6] = [
        ("gfx/", &["lmp"]),
        ("gfx/env/", &["tga"]),
        ("maps/", &["bsp", "lit"]),
        ("music/", &["mp3", "ogg", "opus"]),
        (
            "progs/",
            &["bsp", "lmp", "md5anim", "md5mesh", "mdl", "spr"],
        ),
        ("sound/", &["wav"]),
    ];
    let extension = name.rsplit('.').next().unwrap_or_default();
    let mut kinds = KINDS.iter();
    FILES.contains(&name)
        || kinds.any(|(dir, kinds)| name.starts_with(dir) && kinds.contains(&extension))
}

fn pack_files(files: &GameFiles, names: &[String]) -> Result<Vec<u8>, Failure> {
    let packed = in_parallel(names, |name| {
        let data = files.read(name)?;
        let packed = if data.starts_with(opus::MAGIC) {
            Ok((name.clone(), data))
        } else if let Some((track, "mp3" | "ogg")) = name.rsplit_once('.') {
            pack_music(data).map(|data| (format!("{track}.opus"), data))
        } else if name.ends_with(".wav") {
            pack_sound(data).map(|data| (name.clone(), data))
        } else {
            Ok((name.clone(), data))
        };
        packed.map_err(|e| Failure::from(format!("{name}: {e}")))
    });
    let packed = packed.into_iter().collect::<Result<Vec<_>, _>>()?;
    Ok(write_archive(&packed)?)
}

fn pack_music(data: Vec<u8>) -> Result<Vec<u8>, Failure> {
    let (frames, rate) = decode_music(data)?;
    if frames.is_empty() {
        return Err("no music in the file".into());
    }
    let step = f64::from(rate) / f64::from(opus::RATE);
    let len = (frames.len() as f64 / step).round() as u32;
    let samples = resample(&frames, None, 0.0, step);
    Ok(opus::encode(len, None, MUSIC_BITS, samples)?)
}

fn pack_sound(data: Vec<u8>) -> Result<Vec<u8>, Failure> {
    // The game leaves out what it cannot read, so that must not stop packing.
    let Ok(sound) = Sound::parse(&data) else {
        return Ok(data);
    };
    if sound.rate < MIN_RATE {
        return Ok(data);
    }
    let frames: Vec<[f32; 1]> = sound.samples.iter().map(|&s| [s]).collect();
    let step = f64::from(sound.rate) / f64::from(opus::RATE);
    let len = frames.len() as f64;
    let (len, start, samples) = match sound.loop_start {
        None => (
            (len / step).round(),
            None,
            resample(&frames, None, 0.0, step),
        ),
        // The part that repeats must become a whole number of samples, or it
        // would click. That changes its speed by less than anybody can hear.
        Some(start) => {
            let repeated = len - start as f64;
            let new_repeated = (repeated / step).round();
            let step = repeated / new_repeated;
            let new_start = (start as f64 / step).round();
            let first = start as f64 - new_start * step;
            let samples = resample(&frames, Some(start), first, step);
            (new_start + new_repeated, Some(new_start as u32), samples)
        }
    };
    Ok(opus::encode(len as u32, start, SOUND_BITS, samples)?)
}

/// Samples between those of `source`, from the position `first` on in steps of
/// `step`. Goes on after the end like a mixer does.
fn resample<const N: usize>(
    source: &[[f32; N]],
    loop_start: Option<usize>,
    first: f64,
    step: f64,
) -> impl Iterator<Item = [f32; N]> {
    /// Samples on each side that count.
    const REACH: usize = 24;
    /// Positions between two samples, for which the weights are prepared.
    const PHASES: usize = 512;
    let weight = |distance: f64| {
        let window = (PI * distance / (2 * REACH) as f64).cos().powi(2);
        let x = PI * distance;
        if x.abs() < 1e-9 {
            1.0
        } else {
            (x.sin() / x * window) as f32
        }
    };
    let weights: Vec<[f32; 2 * REACH]> = (0..=PHASES)
        .map(|phase| {
            let part = phase as f64 / PHASES as f64;
            std::array::from_fn(|i| weight(i as f64 - (REACH - 1) as f64 - part))
        })
        .collect();
    let at = move |i: i64| {
        let Ok(i) = usize::try_from(i) else {
            return [0.0; N];
        };
        match (source.get(i), loop_start) {
            (Some(&sample), _) => sample,
            (None, Some(start)) => source[start + (i - source.len()) % (source.len() - start)],
            (None, None) => [0.0; N],
        }
    };
    (0u64..).map(move |i| {
        let position = first + i as f64 * step;
        let phase = (position - position.floor()) * PHASES as f64;
        let part = phase.fract() as f32;
        let (from, to) = (&weights[phase as usize], &weights[phase as usize + 1]);
        let start = position.floor() as i64 - (REACH - 1) as i64;
        let mut sum = [0.0; N];
        for (i, (from, to)) in from.iter().zip(to).enumerate() {
            let sample = at(start + i as i64);
            for (sum, sample) in sum.iter_mut().zip(sample) {
                *sum += sample * (from + (to - from) * part);
            }
        }
        sum
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(seconds: f64) -> f32 {
        (seconds * 441.0 * 2.0 * PI).sin() as f32 * 0.5
    }

    /// One channel with 16 bits per sample.
    fn wav(rate: u32, samples: &[f32], loop_start: Option<u32>) -> Vec<u8> {
        let mut file = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        file.extend(rate.to_le_bytes());
        file.extend([0; 6]);
        file.extend(16u16.to_le_bytes());
        file.extend(b"data");
        file.extend((samples.len() as u32 * 2).to_le_bytes());
        let words = samples.iter().map(|s| (s * 32767.0) as i16);
        file.extend(words.flat_map(i16::to_le_bytes));
        if let Some(start) = loop_start {
            file.extend(b"cue \x1c\0\0\0\x01\0\0\0");
            file.extend([0; 20]);
            file.extend(start.to_le_bytes());
        }
        file
    }

    #[test]
    fn resampling_keeps_the_wave() {
        let source: Vec<[f32; 1]> = (0..4410).map(|i| [wave(f64::from(i) / 44100.0)]).collect();
        let out = resample(&source, None, 0.0, 44100.0 / 48000.0);
        for (i, [sample]) in out.take(4700).enumerate().skip(50) {
            assert!((sample - wave(i as f64 / 48000.0)).abs() < 1e-3, "{i}");
        }
    }

    #[test]
    fn sounds_repeat_without_a_click() {
        // Both the start and the end lie between samples of the new rate.
        let samples: Vec<f32> = (0..20133).map(|i| wave(f64::from(i) / 44100.0)).collect();
        let packed = pack_sound(wav(44100, &samples, Some(133))).unwrap();
        let sound = Sound::parse(&packed).unwrap();
        let start = sound.loop_start.unwrap();
        assert_eq!(sound.rate, 48000);
        assert_eq!(start, 145);
        assert_eq!(sound.samples.len() - start, 21769);
        let end = sound.samples.len();
        // The wave fits 200 times into the part that repeats.
        for i in 0..100 {
            let after = wave((i as f64 + 0.23) / 48000.0 + 133.0 / 44100.0);
            assert!((sound.samples[start + i] - after).abs() < 0.03, "{i}");
        }
        let largest_step = 0.5 * 2.0 * PI as f32 * 441.0 / 48000.0;
        assert!((sound.samples[end - 1] - sound.samples[start]).abs() < largest_step + 0.03);
    }

    #[test]
    fn rough_sounds_stay_as_they_are() {
        let sound = wav(11025, &[0.1, 0.2], None);
        assert_eq!(pack_sound(sound.clone()).unwrap(), sound);
    }

    #[test]
    #[ignore = "needs the game data in gamedata/ or ARQUAKE_DATA"]
    fn a_packed_game_is_the_same_game() {
        let data = std::env::var_os("ARQUAKE_DATA").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../gamedata"),
            Into::into,
        );
        for edition in ["id1", "rerelease/id1"] {
            let dir = data.join(edition);
            if !dir.is_dir() {
                continue;
            }
            let files = GameFiles::open(&dir).unwrap();
            let mut names = files.names().unwrap();
            // Whole games take long to pack.
            names.retain(|name| {
                let is_left_out = name.starts_with("maps/") && !name.contains("e1m1.");
                is_needed(name) && !is_left_out && !name.starts_with("music/")
            });
            assert!(names.len() > 200);
            let file = format!("arquake-{}-{}", std::process::id(), edition.len());
            let path = std::env::temp_dir().join(file);
            fs::write(&path, pack_files(&files, &names).unwrap()).unwrap();
            let packed = GameFiles::open(&path).unwrap();
            fs::remove_file(path).unwrap();
            assert_eq!(packed.packed_names(), names);
            for name in &names {
                let (old, new) = (files.read(name).unwrap(), packed.read(name).unwrap());
                if old == new {
                    continue;
                }
                assert!(name.ends_with(".wav"), "{name} has changed");
                let [old, new] = [old, new].map(|data| Sound::parse(&data).unwrap());
                assert_eq!(old.loop_start.is_some(), new.loop_start.is_some(), "{name}");
                let length = |s: &Sound| s.samples.len() as f64 / f64::from(s.rate);
                assert!((length(&old) - length(&new)).abs() < 1e-4, "{name}");
                // Opus removes a constant offset, which nobody hears.
                let power = |s: &Sound| {
                    let count = s.samples.len() as f32;
                    let offset = s.samples.iter().sum::<f32>() / count;
                    let squares = s.samples.iter().map(|s| (s - offset).powi(2));
                    (squares.sum::<f32>() / count).sqrt()
                };
                assert!((power(&old) - power(&new)).abs() < 0.01, "{name}");
            }
        }
    }
}
