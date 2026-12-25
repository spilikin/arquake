use std::collections::HashMap;

use formats::{GameFiles, Palette, Picture, wad_lumps};
use render::{PictureData, Quad};

const FONT_WIDTH: u32 = 128;
/// Characters are squares of this size.
pub const CHAR: f32 = 8.0;
const COLUMNS: u32 = FONT_WIDTH / CHAR as u32;

/// The original pictures of status bar and menus, and the font.
pub struct Pictures {
    data: Vec<PictureData>,
    /// Without directory and extension.
    numbers: HashMap<String, usize>,
}

impl Pictures {
    pub fn load(files: &GameFiles, palette: &Palette) -> formats::Result<Self> {
        let wad = files.read("gfx.wad")?;
        let lumps = wad_lumps(&wad)?;
        let mut pictures = Self {
            data: Vec::new(),
            numbers: HashMap::new(),
        };
        let colors = |pixels: &[u8], hole: u8| -> Vec<[u8; 4]> {
            let color = |&index: &u8| {
                let [r, g, b] = palette.rgb(index);
                [r, g, b, 255 * u8::from(index != hole)]
            };
            pixels.iter().map(color).collect()
        };

        let font = lumps.iter().find(|(name, _)| name == "conchars");
        let font = font.map_or(&[][..], |(_, data)| data);
        pictures.add(
            "conchars",
            PictureData {
                size: [FONT_WIDTH, font.len() as u32 / FONT_WIDTH],
                pixels: colors(font, 0),
            },
        );
        let mut add = |name: &str, data: &[u8]| {
            if let Ok(picture) = Picture::parse(data) {
                let pixels = colors(&picture.pixels, 255);
                let size = picture.size;
                pictures.add(name, PictureData { size, pixels });
            }
        };
        for (name, data) in lumps.iter().filter(|(name, _)| name != "conchars") {
            add(name, data);
        }
        for path in files.packed_names() {
            let name = path
                .strip_prefix("gfx/")
                .and_then(|n| n.strip_suffix(".lmp"));
            let name = name.filter(|n| !["palette", "colormap", "pop"].contains(n));
            if let Some(name) = name {
                add(name, &files.read(path)?);
            }
        }
        Ok(pictures)
    }

    fn add(&mut self, name: &str, picture: PictureData) {
        self.numbers.insert(name.into(), self.data.len());
        self.data.push(picture);
    }

    pub fn data(&self) -> &[PictureData] {
        &self.data
    }

    fn find(&self, name: &str) -> Option<(usize, [f32; 2])> {
        let number = *self.numbers.get(name)?;
        Some((number, self.data[number].size.map(|n| n as f32)))
    }
}

pub type Color = [f32; 4];
pub const WHITE: Color = [1.0; 4];

/// Collects what is drawn on top of the scene, in the units of the original
/// low resolution pictures.
pub struct Canvas<'a> {
    pictures: &'a Pictures,
    quads: Vec<Quad>,
    /// Pixels per unit.
    scale: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Font {
    White,
    Bronze,
}

impl<'a> Canvas<'a> {
    /// The scale is a whole number, or the pictures would get uneven pixels.
    pub fn new(pictures: &'a Pictures, size: [u32; 2]) -> Self {
        const WIDTH: f32 = 320.0;
        const HEIGHT: f32 = 240.0;
        let [width, height] = size.map(|n| n as f32);
        let scale = (width / WIDTH).min(height / HEIGHT).floor().max(1.0);
        Self {
            pictures,
            quads: Vec::new(),
            scale,
            width: width / scale,
            height: height / scale,
        }
    }

    pub fn finish(self) -> Vec<Quad> {
        self.quads
    }

    /// Left edge of something in the middle. On a whole pixel.
    pub fn centered(&self, width: f32) -> f32 {
        ((self.width - width) / 2.0 * self.scale).floor() / self.scale
    }

    fn add(&mut self, picture: Option<usize>, source: [f32; 4], target: [f32; 4], color: Color) {
        let target = target.map(|v| (v * self.scale).round());
        self.quads.push(Quad {
            picture,
            source,
            target,
            color,
        });
    }

    pub fn fill(&mut self, target: [f32; 4], color: Color) {
        self.add(None, [0.0; 4], target, color);
    }

    pub fn tint(&mut self, color: Color) {
        self.fill([0.0, 0.0, self.width, self.height], color);
    }

    pub fn picture(&mut self, name: &str, x: f32, y: f32) {
        if let Some((number, [w, h])) = self.pictures.find(name) {
            self.add(Some(number), [0.0, 0.0, w, h], [x, y, w, h], WHITE);
        }
    }

    pub fn picture_centered(&mut self, name: &str, y: f32) {
        if let Some((_, [width, _])) = self.pictures.find(name) {
            self.picture(name, self.centered(width), y);
        }
    }

    /// Covers the screen, cutting off what does not fit.
    pub fn background(&mut self, name: &str) {
        if let Some((number, [w, h])) = self.pictures.find(name) {
            let scale = (self.width / w).max(self.height / h);
            let (sw, sh) = (self.width / scale, self.height / scale);
            let source = [(w - sw) / 2.0, (h - sh) / 2.0, sw, sh];
            let target = [0.0, 0.0, self.width, self.height];
            self.add(Some(number), source, target, WHITE);
        }
    }

    pub fn glyph(&mut self, glyph: u8, x: f32, y: f32) {
        let Some((font, _)) = self.pictures.find("conchars") else {
            return;
        };
        if glyph & 127 == b' ' {
            return;
        }
        let glyph = u32::from(glyph);
        let [u, v] = [glyph % COLUMNS, glyph / COLUMNS].map(|n| n as f32 * CHAR);
        self.add(Some(font), [u, v, CHAR, CHAR], [x, y, CHAR, CHAR], WHITE);
    }

    /// One line. The font has all characters twice, the second time in bronze.
    pub fn text(&mut self, text: &str, x: f32, y: f32, font: Font) {
        for (i, c) in text.chars().enumerate() {
            let glyph = u8::try_from(c).unwrap_or(b'?');
            let glyph = match font {
                Font::White => glyph,
                Font::Bronze => glyph | 128,
            };
            self.glyph(glyph, x + i as f32 * CHAR, y);
        }
    }

    pub fn text_centered(&mut self, text: &str, y: f32, font: Font) {
        for (i, line) in text.lines().enumerate() {
            let x = self.centered(line.chars().count() as f32 * CHAR);
            self.text(line, x, y + i as f32 * CHAR, font);
        }
    }

    /// Large digits, aligned to the right end of `digits` places.
    pub fn number(&mut self, number: i32, x: f32, y: f32, digits: usize, red: bool) {
        const WIDTH: f32 = 24.0;
        let text = number.to_string();
        let skipped = text.len().saturating_sub(digits);
        let text = &text[skipped..];
        let start = x + (digits - text.len()) as f32 * WIDTH;
        for (i, c) in text.chars().enumerate() {
            let digit = if c == '-' {
                "minus".into()
            } else {
                c.to_string()
            };
            let name = format!("{}_{digit}", if red { "anum" } else { "num" });
            self.picture(&name, start + i as f32 * WIDTH, y);
        }
    }
}
