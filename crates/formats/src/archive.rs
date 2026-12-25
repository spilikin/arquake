//! A whole game in one small file.
//!
//! Files are cut into blocks, and equal blocks are stored once. Maps are cut
//! at their sections and textures, because many maps share textures. Before
//! compression, a [`Filter`] brings similar bytes together. Everything comes
//! back bit for bit, so checksums of maps stay valid.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::num::NonZero;
use std::ops::Range;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use lzma_rust2::{LzmaOptions, LzmaReader, LzmaWriter};

use crate::reader::Reader;
use crate::{Error, Result, opus};

const MAGIC: &[u8; 4] = b"ARQ1";
const HEADER_SIZE: usize = 12;
const BLOCK_ENTRY_SIZE: usize = 13;
/// Damaged files must not make us reserve all memory.
const MAX_SIZE: u32 = 1 << 28;
const MAX_DICTIONARY: u32 = 1 << 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    Stored,
    /// First the first byte of every record of this size, then the second.
    Columns(u8),
    /// Colored light: green, then how far red and blue are from it.
    Color,
    /// Plain light: how far it is from the brightest part of the colored light
    /// in another block.
    Light {
        color: u32,
    },
}

const PLAIN: Filter = Filter::Columns(1);

impl Filter {
    const COLOR: u8 = 254;
    const LIGHT: u8 = 255;

    fn encode(self) -> (u8, u32) {
        match self {
            Self::Stored => (0, 0),
            Self::Columns(size) => (size, 0),
            Self::Color => (Self::COLOR, 0),
            Self::Light { color } => (Self::LIGHT, color),
        }
    }

    fn decode(kind: u8, color: u32) -> Self {
        match kind {
            0 => Self::Stored,
            Self::COLOR => Self::Color,
            Self::LIGHT => Self::Light { color },
            size => Self::Columns(size),
        }
    }

    /// Bits of context for LZMA: from the byte before and from the position.
    fn context(self) -> (u32, u32) {
        match self {
            PLAIN => (3, 2),
            Self::Columns(_) | Self::Stored => (3, 0),
            Self::Color | Self::Light { .. } => (4, 0),
        }
    }

    /// `color` holds the original bytes of the block that `Light` names.
    fn apply(self, data: &[u8], color: &[u8]) -> Vec<u8> {
        match self {
            Self::Stored | PLAIN => data.to_vec(),
            Self::Columns(size) => {
                let (records, rest) = data.split_at(data.len() - data.len() % usize::from(size));
                let columns = (0..usize::from(size))
                    .flat_map(|i| records.iter().skip(i).step_by(size.into()));
                columns.chain(rest).copied().collect()
            }
            Self::Color => {
                let (pixels, rest) = data.as_chunks::<3>();
                let green = pixels.iter().map(|p| p[1]);
                let red = pixels.iter().map(|p| p[0].wrapping_sub(p[1]));
                let blue = pixels.iter().map(|p| p[2].wrapping_sub(p[1]));
                let rest = rest.iter().copied();
                green.chain(red).chain(blue).chain(rest).collect()
            }
            Self::Light { .. } => {
                let pairs = data.iter().zip(brightest(color));
                pairs.map(|(light, max)| light.wrapping_sub(max)).collect()
            }
        }
    }

    fn undo(self, data: Vec<u8>, color: &[u8]) -> Vec<u8> {
        match self {
            Self::Stored | PLAIN => data,
            Self::Columns(size) => {
                let size = usize::from(size);
                let count = data.len() / size;
                let mut out = data.clone();
                for (i, record) in out.chunks_exact_mut(size).enumerate() {
                    for (column, byte) in record.iter_mut().enumerate() {
                        *byte = data[column * count + i];
                    }
                }
                out
            }
            Self::Color => {
                let count = data.len() / 3;
                let mut out = data.clone();
                for (i, pixel) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    let green = data[i];
                    let [red, blue] = [1, 2].map(|n| data[n * count + i].wrapping_add(green));
                    *pixel = [red, green, blue];
                }
                out
            }
            Self::Light { .. } => {
                let pairs = data.iter().zip(brightest(color));
                pairs.map(|(rest, max)| rest.wrapping_add(max)).collect()
            }
        }
    }
}

fn brightest(color: &[u8]) -> impl Iterator<Item = u8> {
    let pixels = color.as_chunks::<3>().0.iter();
    pixels.map(|&[r, g, b]| r.max(g).max(b))
}

struct Block {
    offset: u64,
    /// Size in the file.
    size: u32,
    /// Size of the contents.
    len: u32,
    filter: Filter,
}

/// An opened archive.
pub(crate) struct Archive {
    file: Mutex<File>,
    blocks: Vec<Block>,
    files: HashMap<String, Vec<u32>>,
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let file_size = file.metadata()?.len();
        let mut header = [0; HEADER_SIZE];
        file.read_exact(&mut header)?;
        let mut r = Reader::new(&header);
        if &r.array::<4>()? != MAGIC {
            return Err(Error::invalid("not a game file"));
        }
        let (size, len) = (r.u32()?, r.u32()?);
        let mut offset = HEADER_SIZE as u64 + u64::from(size);
        if offset > file_size || len > MAX_SIZE {
            return Err(Error::invalid("the game file is truncated"));
        }
        let mut directory = vec![0; size as usize];
        file.read_exact(&mut directory)?;
        let directory = decompress(&directory, len, PLAIN)?;

        let mut r = Reader::new(&directory);
        let count = r.u32()? as usize;
        let mut entries = Reader::new(r.bytes(count.saturating_mul(BLOCK_ENTRY_SIZE))?);
        let mut blocks = Vec::with_capacity(count);
        for _ in 0..count {
            let (size, len) = (entries.u32()?, entries.u32()?);
            let [kind] = entries.array()?;
            let filter = Filter::decode(kind, entries.u32()?);
            if len > MAX_SIZE || (filter == Filter::Stored && size != len) {
                return Err(Error::invalid("block with a wrong size"));
            }
            blocks.push(Block {
                offset,
                size,
                len,
                filter,
            });
            offset += u64::from(size);
        }
        if offset > file_size {
            return Err(Error::invalid("the game file is truncated"));
        }
        for block in &blocks {
            if let Filter::Light { color } = block.filter {
                let color = blocks.get(color as usize);
                let color = color.filter(|c| !matches!(c.filter, Filter::Light { .. }));
                if color.is_none_or(|c| c.len / 3 != block.len) {
                    return Err(Error::invalid("light without its colors"));
                }
            }
        }

        let mut files = HashMap::new();
        while r.remaining() > 0 {
            let len = r.u16()?;
            let name = String::from_utf8_lossy(r.bytes(len.into())?).into_owned();
            let count = r.u32()? as usize;
            let numbers = r.bytes(count.saturating_mul(4))?.as_chunks::<4>().0;
            let numbers: Vec<_> = numbers.iter().map(|&n| u32::from_le_bytes(n)).collect();
            let mut lens = numbers.iter().map(|&n| Some(blocks.get(n as usize)?.len));
            let len = lens.try_fold(0, |sum: u32, len| sum.checked_add(len?));
            if len.is_none_or(|len| len > MAX_SIZE) {
                return Err(Error::invalid(format!("{name} has a wrong size")));
            }
            files.insert(name, numbers);
        }
        Ok(Self {
            file: Mutex::new(file),
            blocks,
            files,
        })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.files.contains_key(name)
    }

    pub fn read(&self, name: &str) -> Option<Result<Vec<u8>>> {
        let blocks = self.files.get(name)?;
        let read = || {
            let mut data = Vec::new();
            for &block in blocks {
                data.extend(self.block(block)?);
            }
            Ok(data)
        };
        Some(read())
    }

    fn block(&self, number: u32) -> Result<Vec<u8>> {
        let block = &self.blocks[number as usize];
        let mut data = vec![0; block.size as usize];
        {
            let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
            file.seek(SeekFrom::Start(block.offset))?;
            file.read_exact(&mut data)?;
        }
        if block.filter == Filter::Stored {
            return Ok(data);
        }
        let color = match block.filter {
            Filter::Light { color } => self.block(color)?,
            _ => Vec::new(),
        };
        let data = decompress(&data, block.len, block.filter)?;
        Ok(block.filter.undo(data, &color))
    }
}

fn dictionary_size(len: u32) -> u32 {
    len.clamp(1 << 12, MAX_DICTIONARY)
}

fn decompress(data: &[u8], len: u32, filter: Filter) -> Result<Vec<u8>> {
    let (before, position) = filter.context();
    let dictionary = dictionary_size(len);
    let mut reader = LzmaReader::new(data, len.into(), before, 0, position, dictionary, None)?;
    let mut out = vec![0; len as usize];
    reader.read_exact(&mut out)?;
    Ok(out)
}

fn compress(data: &[u8], filter: Filter) -> Result<Vec<u8>> {
    let mut options = LzmaOptions::with_preset(9);
    options.dict_size = dictionary_size(data.len() as u32);
    (options.lc, options.pb) = filter.context();
    options.nice_len = LzmaOptions::NICE_LEN_MAX;
    let mut writer = LzmaWriter::new_no_header(Vec::new(), &options, false)?;
    writer.write_all(data)?;
    Ok(writer.finish()?)
}

/// Puts files with lower case names into an archive.
pub fn write_archive(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut blocks: Vec<(&[u8], Filter)> = Vec::new();
    let mut known: HashMap<(&[u8], bool), u32> = HashMap::new();
    let mut directory = Vec::new();
    let mut add = |data, filter| {
        // Light must not become the colors of other light.
        let is_light = matches!(filter, Filter::Light { .. });
        *known.entry((data, is_light)).or_insert_with(|| {
            blocks.push((data, filter));
            blocks.len() as u32 - 1
        })
    };
    for (name, data) in files {
        let color = name.strip_suffix(".bsp").and_then(|map| {
            let lit = format!("{map}.lit");
            let (_, lit) = files.iter().find(|(name, _)| *name == lit)?;
            let colors = lit.get(LIT_HEADER_SIZE..)?;
            Some((add(colors, Filter::Color), colors.len()))
        });
        let numbers: Vec<u32> = cut(name, data)
            .into_iter()
            .map(|(range, filter)| {
                let filter = match (filter, color) {
                    (Filter::Light { .. }, Some((color, len))) if len / 3 == range.len() => {
                        Filter::Light { color }
                    }
                    (Filter::Light { .. }, _) => PLAIN,
                    _ => filter,
                };
                add(&data[range], filter)
            })
            .collect();
        directory.extend((name.len() as u16).to_le_bytes());
        directory.extend(name.as_bytes());
        directory.extend((numbers.len() as u32).to_le_bytes());
        directory.extend(numbers.iter().flat_map(|n| n.to_le_bytes()));
    }

    let packed = pack_blocks(&blocks)?;
    let mut entries = (blocks.len() as u32).to_le_bytes().to_vec();
    for ((data, _), (packed, filter)) in blocks.iter().zip(&packed) {
        let (kind, color) = filter.encode();
        entries.extend((packed.len() as u32).to_le_bytes());
        entries.extend((data.len() as u32).to_le_bytes());
        entries.push(kind);
        entries.extend(color.to_le_bytes());
    }
    entries.extend(directory);
    let directory = compress(&entries, PLAIN)?;
    let mut out = MAGIC.to_vec();
    out.extend((directory.len() as u32).to_le_bytes());
    out.extend((entries.len() as u32).to_le_bytes());
    out.extend(directory);
    for (packed, _) in packed {
        out.extend(packed);
    }
    Ok(out)
}

/// Compresses every block, or stores it if that is smaller.
fn pack_blocks(blocks: &[(&[u8], Filter)]) -> Result<Vec<(Vec<u8>, Filter)>> {
    let pack = |&(data, filter): &(&[u8], Filter)| {
        if filter != Filter::Stored {
            let color = match filter {
                Filter::Light { color } => blocks[color as usize].0,
                _ => &[],
            };
            let packed = compress(&filter.apply(data, color), filter)?;
            if packed.len() < data.len() {
                return Ok((packed, filter));
            }
        }
        Ok((data.to_vec(), Filter::Stored))
    };
    in_parallel(blocks, pack).into_iter().collect()
}

/// Runs `work` for all items on all processors and keeps their order.
pub fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, NonZero::get);
    let mut results: Vec<(usize, R)> = std::thread::scope(|scope| {
        let run = || {
            let numbers = std::iter::repeat_with(|| next.fetch_add(1, Ordering::Relaxed));
            let items = numbers.map_while(|i| Some((i, items.get(i)?)));
            items.map(|(i, item)| (i, work(item))).collect::<Vec<_>>()
        };
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(run)).collect();
        let results = threads.into_iter().map(|t| t.join());
        results
            .flat_map(|r| r.unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    results.sort_by_key(|&(i, _)| i);
    results.into_iter().map(|(_, result)| result).collect()
}

const LIT_HEADER_SIZE: usize = 8;

/// The blocks of a file, without gaps. `Light` still lacks its colors.
fn cut(name: &str, data: &[u8]) -> Vec<(Range<usize>, Filter)> {
    let whole = vec![(0..data.len(), PLAIN)];
    if data.starts_with(opus::MAGIC) {
        return vec![(0..data.len(), Filter::Stored)];
    }
    if name.ends_with(".lit") && data.len() > LIT_HEADER_SIZE {
        return vec![
            (0..LIT_HEADER_SIZE, PLAIN),
            (LIT_HEADER_SIZE..data.len(), Filter::Color),
        ];
    }
    if name.ends_with(".bsp") {
        return cut_map(data).unwrap_or(whole);
    }
    whole
}

/// `None` if the file is not laid out like maps usually are.
fn cut_map(data: &[u8]) -> Option<Vec<(Range<usize>, Filter)>> {
    const TEXTURES: usize = 2;
    const LIGHT: usize = 8;
    /// Number of a section and the size of its records in both kinds of maps,
    /// where sorting by columns helps.
    const RECORDS: [(usize, u8, u8); 5] =
        [(5, 24, 44), (7, 20, 28), (9, 8, 12), (11, 2, 4), (13, 4, 4)];
    let mut r = Reader::new(data);
    let is_wide = &r.array::<4>().ok()? == b"BSP2";
    let mut sections = Vec::new();
    for number in 0..15 {
        let start = r.u32().ok()? as usize;
        let end = start.checked_add(r.u32().ok()? as usize)?;
        let section = data.get(start..end)?;
        let records = RECORDS.iter().find(|r| r.0 == number);
        let filter = match (number, records) {
            (LIGHT, _) => Filter::Light { color: 0 },
            (_, Some(&(_, narrow, wide))) => Filter::Columns(if is_wide { wide } else { narrow }),
            _ => PLAIN,
        };
        if number != TEXTURES || section.is_empty() {
            sections.push((start..end, filter));
            continue;
        }
        let mut r = Reader::new(section);
        let count = r.u32().ok()?;
        let mut cuts = vec![0, section.len()];
        for _ in 0..count {
            // Missing textures have a negative offset.
            let offset = usize::try_from(r.i32().ok()?).ok();
            cuts.extend(offset.filter(|&offset| offset < section.len()));
        }
        cuts.sort_unstable();
        cuts.dedup();
        let textures = cuts.windows(2).map(|w| (start + w[0]..start + w[1], PLAIN));
        sections.extend(textures);
    }
    sections.retain(|(range, _)| !range.is_empty());
    sections.sort_by_key(|(range, _)| range.start);

    let mut blocks = Vec::new();
    let mut end = 0;
    for (range, filter) in sections {
        if range.start < end {
            return None;
        }
        if range.start > end {
            blocks.push((end..range.start, PLAIN));
        }
        end = range.end;
        blocks.push((range, filter));
    }
    if end < data.len() {
        blocks.push((end..data.len(), PLAIN));
    }
    Some(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(len: usize) -> Vec<u8> {
        let mut state = 1u32;
        let bytes = std::iter::repeat_with(|| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        });
        bytes.take(len).collect()
    }

    #[test]
    fn filters_can_be_undone() {
        for len in [0, 1, 2, 3, 100, 101] {
            let data = noise(len);
            let color = noise(len * 3);
            for filter in [
                PLAIN,
                Filter::Columns(7),
                Filter::Columns(253),
                Filter::Color,
                Filter::Light { color: 0 },
            ] {
                let applied = filter.apply(&data, &color);
                assert_eq!(filter.undo(applied, &color), data, "{filter:?}, {len}");
            }
        }
    }

    /// A map with two textures between its header and its light.
    fn map(second_texture: u8, light: &[u8]) -> Vec<u8> {
        let mut textures = 2u32.to_le_bytes().to_vec();
        textures.extend(12u32.to_le_bytes());
        textures.extend(512u32.to_le_bytes());
        textures.extend([1; 500]);
        textures.extend([second_texture; 300]);
        let mut data = 29u32.to_le_bytes().to_vec();
        for number in 0..15 {
            let (start, len) = match number {
                2 => (124, textures.len()),
                // One byte is left out before the light.
                8 => (125 + textures.len(), light.len()),
                _ => (0, 0),
            };
            data.extend((start as u32).to_le_bytes());
            data.extend((len as u32).to_le_bytes());
        }
        data.extend(textures);
        data.push(77);
        data.extend(light);
        data
    }

    fn open(data: &[u8], name: &str) -> Result<Archive> {
        let path = std::env::temp_dir().join(format!("arquake-{}-{name}", std::process::id()));
        std::fs::write(&path, data).unwrap();
        let archive = Archive::open(&path);
        std::fs::remove_file(path).unwrap();
        archive
    }

    fn samples() -> Vec<(String, Vec<u8>)> {
        let colors = noise(600);
        let light: Vec<u8> = brightest(&colors).collect();
        let lit = [b"QLIT\x01\0\0\0", &colors[..]].concat();
        let files = [
            ("empty", Vec::new()),
            ("maps/a.bsp", map(2, &light)),
            ("maps/a.lit", lit),
            ("maps/b.bsp", map(3, &[9; 40])),
            ("maps/broken.bsp", map(2, &light)[..300].to_vec()),
            ("noise", noise(3000)),
        ];
        files.map(|(name, data)| (name.into(), data)).into()
    }

    #[test]
    fn files_come_back_unchanged() {
        let files = samples();
        let archive = open(&write_archive(&files).unwrap(), "same").unwrap();
        for (name, data) in &files {
            assert_eq!(&archive.read(name).unwrap().unwrap(), data, "{name}");
        }
        assert!(archive.read("missing").is_none());
        let shared = |name: &str| archive.files[name].clone();
        let both = shared("maps/a.bsp");
        let both = both.iter().filter(|n| shared("maps/b.bsp").contains(n));
        assert_eq!(both.count(), 3, "texture table, first texture and gap");
        let light = shared("maps/a.bsp").into_iter();
        let mut light = light.map(|n| &archive.blocks[n as usize]);
        assert!(light.any(|b| matches!(b.filter, Filter::Light { .. }) && b.size < 20));
    }

    #[test]
    fn damaged_archives_never_panic() {
        let good = write_archive(&samples()).unwrap();
        let try_all = |data: &[u8]| {
            if let Ok(archive) = open(data, "damaged") {
                for name in archive.names() {
                    let _ = archive.read(name);
                }
            }
        };
        for at in (0..good.len()).step_by(3) {
            try_all(&good[..at]);
            let mut bad = good.clone();
            bad[at] ^= 0x55;
            try_all(&bad);
        }
    }
}
