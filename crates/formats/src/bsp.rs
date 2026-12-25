//! BSP version 29 maps, plus the BSP2 variant with 32-bit indices.

use pmove::{BspHulls, ClipNode, Contents, Hull, Plane, Vec3};

use crate::entities::{self, Entity};
use crate::reader::{Reader, latin1, slice};
use crate::{Error, Result};

const NUM_LUMPS: usize = 15;
const MAX_TEXTURE_SIZE: u32 = 4096;
/// Light samples along one side of a face. The original stops at 18.
const MAX_LIGHT_SAMPLES: i32 = 256;

pub struct Bsp {
    pub entities: Vec<Entity>,
    pub planes: Vec<Plane>,
    /// Texture slots can be empty.
    pub textures: Vec<Option<Texture>>,
    pub faces: Vec<Face>,
    pub nodes: Vec<Node>,
    pub leafs: Vec<Leaf>,
    /// Face indices, referenced by [`Leaf::faces`].
    pub leaf_faces: Vec<u32>,
    /// Model 0 is the world, the others are doors, lifts and so on.
    pub models: Vec<Model>,
    /// RGB, 128 is normal brightness. Empty means the map is not lit at all and
    /// shows at full brightness.
    pub lighting: Vec<[u8; 3]>,
    visibility: Vec<u8>,
    point_nodes: Vec<ClipNode>,
    clip_nodes: Vec<ClipNode>,
}

/// Collision trees for things of different sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HullSize {
    Point,
    /// 32 units wide and 56 high.
    Player,
    /// 64 units wide and 88 high, for big monsters.
    Large,
}

pub struct Texture {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Palette indices of the full-size image.
    pub pixels: Vec<u8>,
}

pub struct Face {
    pub normal: [f32; 3],
    /// Convex outline.
    pub vertices: Vec<[f32; 3]>,
    /// Texture coordinates in texels: `dot(position, xyz) + w`.
    pub tex_vecs: [[f32; 4]; 2],
    pub texture: usize,
    pub light: Option<FaceLight>,
}

/// Light samples, one per 16 texels.
#[derive(Clone, Copy, Debug)]
pub struct FaceLight {
    /// Texture coordinate of the first sample.
    pub origin: [i32; 2],
    pub size: [u32; 2],
    /// One layer of `size` samples per style other than 255.
    pub styles: [u8; 4],
    pub offset: usize,
}

impl FaceLight {
    pub fn layers(&self) -> usize {
        self.styles.iter().take_while(|&&s| s != 255).count()
    }
}

pub struct Node {
    pub plane: u32,
    /// Negative values are leafs: `!child`.
    pub children: [i32; 2],
    /// Faces that lie on the plane.
    faces: std::ops::Range<usize>,
}

pub struct Leaf {
    pub contents: Contents,
    vis_offset: Option<usize>,
    pub faces: std::ops::Range<usize>,
    /// Loudness of the sounds of water, sky, slime and lava.
    pub ambience: [u8; 4],
}

pub struct Model {
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub origin: [f32; 3],
    head_nodes: [i32; 3],
    vis_leafs: usize,
    pub faces: std::ops::Range<usize>,
}

/// Record layouts differ between the two formats only in integer width.
#[derive(Clone, Copy)]
struct Layout {
    wide: bool,
}

impl Layout {
    fn index(self, r: &mut Reader) -> Result<u32> {
        if self.wide {
            r.u32()
        } else {
            r.u16().map(u32::from)
        }
    }

    fn child(self, r: &mut Reader) -> Result<i32> {
        if self.wide {
            r.i32()
        } else {
            r.i16().map(i32::from)
        }
    }

    fn bounds(self, r: &mut Reader) -> Result<()> {
        r.bytes(if self.wide { 24 } else { 12 }).map(drop)
    }

    fn size(self, narrow: usize, wide: usize) -> usize {
        if self.wide { wide } else { narrow }
    }
}

struct RawFace {
    plane: u32,
    back: bool,
    first_edge: u32,
    num_edges: u32,
    tex_info: u32,
    styles: [u8; 4],
    light_offset: i32,
}

struct TexInfo {
    vecs: [[f32; 4]; 2],
    texture: usize,
    /// Sky and liquids have no light samples.
    unlit: bool,
}

fn records<T>(
    lump: &[u8],
    size: usize,
    name: &str,
    mut read: impl FnMut(&mut Reader) -> Result<T>,
) -> Result<Vec<T>> {
    if !lump.len().is_multiple_of(size) {
        return Err(Error::invalid(format!("odd size of {name} section")));
    }
    lump.chunks_exact(size)
        .map(|record| read(&mut Reader::new(record)))
        .collect()
}

fn get<'a, T>(items: &'a [T], index: u32, name: &str) -> Result<&'a T> {
    items
        .get(index as usize)
        .ok_or_else(|| Error::invalid(format!("{name} index out of range")))
}

fn range(first: u32, count: u32, len: usize, name: &str) -> Result<std::ops::Range<usize>> {
    let range = first as usize..first as usize + count as usize;
    if range.end > len {
        return Err(Error::invalid(format!("{name} range out of bounds")));
    }
    Ok(range)
}

/// Every child must point to a later record, or a trace could loop forever.
/// Compilers write trees in this order.
fn check_tree(children: impl Iterator<Item = [i32; 2]>, len: usize, name: &str) -> Result<()> {
    for (i, children) in children.enumerate() {
        for child in children {
            if child >= 0 && (child as usize <= i || child as usize >= len) {
                return Err(Error::invalid(format!("broken {name} tree")));
            }
        }
    }
    Ok(())
}

impl Bsp {
    /// `lit` holds the contents of the matching `.lit` file with colored light.
    pub fn parse(data: &[u8], lit: Option<&[u8]>) -> Result<Self> {
        let mut r = Reader::new(data);
        let layout = match &r.array::<4>()? {
            [29, 0, 0, 0] => Layout { wide: false },
            b"BSP2" => Layout { wide: true },
            _ => return Err(Error::invalid("not a Quake map")),
        };
        let mut lumps = [&data[..0]; NUM_LUMPS];
        for lump in &mut lumps {
            *lump = slice(data, r.i32()?, r.i32()?)?;
        }
        let [
            entity_text,
            planes,
            textures,
            vertices,
            visibility,
            nodes,
            tex_infos,
            faces,
            lighting,
            clip_nodes,
            leafs,
            leaf_faces,
            edges,
            surf_edges,
            models,
        ] = lumps;

        let entities = entities::parse(&latin1(entity_text))?;
        let planes = records(planes, 20, "plane", read_plane)?;
        let textures = read_textures(textures)?;
        let vertices = records(vertices, 12, "vertex", |r| r.vec3())?;
        let edges = records(edges, layout.size(4, 8), "edge", |r| {
            Ok([layout.index(r)?, layout.index(r)?])
        })?;
        let surf_edges = records(surf_edges, 4, "face edge", |r| r.i32())?;
        let tex_infos = records(tex_infos, 40, "texture info", |r| {
            let mut vecs = [[0.0; 4]; 2];
            for value in vecs.as_flattened_mut() {
                *value = r.f32()?;
            }
            Ok(TexInfo {
                vecs,
                texture: r.u32()? as usize,
                unlit: r.i32()? & 1 != 0,
            })
        })?;

        let lighting: Vec<[u8; 3]> = match lit {
            Some(lit) => lit_colors(lit, lighting.len())?.as_chunks().0.to_vec(),
            None => lighting.iter().map(|&l| [l; 3]).collect(),
        };

        let faces = records(faces, layout.size(20, 28), "face", |r| {
            Ok(RawFace {
                plane: layout.index(r)?,
                back: layout.index(r)? != 0,
                first_edge: r.u32()?,
                num_edges: layout.index(r)?,
                tex_info: layout.index(r)?,
                styles: r.array()?,
                light_offset: r.i32()?,
            })
        })?;
        // Sorted starts of all light blocks, with the end of the data last.
        let mut light_offsets: Vec<usize> = Vec::new();
        if !lighting.is_empty() {
            let offsets = faces
                .iter()
                .filter_map(|f| usize::try_from(f.light_offset).ok());
            light_offsets.extend(offsets.filter(|&offset| offset < lighting.len()));
            light_offsets.push(lighting.len());
            light_offsets.sort_unstable();
            light_offsets.dedup();
        }
        let faces: Vec<Face> = faces
            .iter()
            .map(|raw| {
                let outline = range(raw.first_edge, raw.num_edges, surf_edges.len(), "edge")?;
                let vertices = surf_edges[outline]
                    .iter()
                    .map(|&e| {
                        // Negative edges run backwards.
                        let edge = get(&edges, e.unsigned_abs(), "edge")?;
                        get(&vertices, edge[(e < 0) as usize], "vertex").copied()
                    })
                    .collect::<Result<_>>()?;
                let plane = get(&planes, raw.plane, "plane")?;
                let tex_info = get(&tex_infos, raw.tex_info, "texture info")?;
                build_face(
                    raw,
                    plane,
                    tex_info,
                    vertices,
                    textures.len(),
                    &light_offsets,
                )
            })
            .collect::<Result<_>>()?;

        let nodes = records(nodes, layout.size(24, 44), "node", |r| {
            let plane = r.u32()?;
            get(&planes, plane, "plane")?;
            let children = [layout.child(r)?, layout.child(r)?];
            layout.bounds(r)?;
            let (first, count) = (layout.index(r)?, layout.index(r)?);
            Ok(Node {
                plane,
                children,
                faces: range(first, count, faces.len(), "face")?,
            })
        })?;
        let clip_nodes = records(clip_nodes, layout.size(8, 12), "clip node", |r| {
            let plane = r.u32()?;
            get(&planes, plane, "plane")?;
            // More than 32767 nodes wrap into the negative range. Contents
            // only use the last few values.
            let child = |r: &mut Reader| -> Result<i32> {
                Ok(match layout.child(r)? {
                    c if !layout.wide && c < -15 => c + 65536,
                    c => c,
                })
            };
            Ok(ClipNode {
                plane,
                children: [child(r)?, child(r)?],
            })
        })?;

        let leaf_faces = records(leaf_faces, layout.size(2, 4), "leaf face", |r| {
            let index = layout.index(r)?;
            get(&faces, index, "face")?;
            Ok(index)
        })?;
        let leafs = records(leafs, layout.size(28, 44), "leaf", |r| {
            let contents = Contents(r.i32()?);
            let vis_offset = usize::try_from(r.i32()?).ok();
            layout.bounds(r)?;
            Ok(Leaf {
                contents,
                vis_offset: vis_offset.filter(|_| !visibility.is_empty()),
                faces: range(
                    layout.index(r)?,
                    layout.index(r)?,
                    leaf_faces.len(),
                    "leaf face",
                )?,
                ambience: r.array()?,
            })
        })?;

        check_tree(nodes.iter().map(|n| n.children), nodes.len(), "node")?;
        check_tree(
            clip_nodes.iter().map(|n| n.children),
            clip_nodes.len(),
            "clip node",
        )?;
        let mut point_nodes = Vec::with_capacity(nodes.len());
        for node in &nodes {
            let mut children = node.children;
            for child in children.iter_mut().filter(|c| **c < 0) {
                *child = get(&leafs, !*child as u32, "leaf")?.contents.0;
                if *child >= 0 {
                    return Err(Error::invalid("bad leaf contents"));
                }
            }
            point_nodes.push(ClipNode {
                plane: node.plane,
                children,
            });
        }

        let models = records(models, 64, "model", |r| {
            let (mins, maxs, origin) = (r.vec3()?, r.vec3()?, r.vec3()?);
            let head_nodes = [r.i32()?, r.i32()?, r.i32()?];
            r.bytes(4)?;
            let vis_leafs = r.u32()? as usize;
            let trees = [point_nodes.len(), clip_nodes.len(), clip_nodes.len()];
            for (head, len) in head_nodes.into_iter().zip(trees) {
                if head >= 0 && head as usize >= len {
                    return Err(Error::invalid("model tree index out of range"));
                }
            }
            if vis_leafs >= leafs.len().max(1) {
                return Err(Error::invalid("model has too many leafs"));
            }
            Ok(Model {
                mins,
                maxs,
                origin,
                head_nodes,
                vis_leafs,
                faces: range(r.u32()?, r.u32()?, faces.len(), "face")?,
            })
        })?;
        if models.first().is_none_or(|world| world.head_nodes[0] < 0) {
            return Err(Error::invalid("map without a world"));
        }

        Ok(Self {
            entities,
            planes,
            textures,
            faces,
            nodes,
            leafs,
            leaf_faces,
            models,
            lighting,
            visibility: visibility.to_vec(),
            point_nodes,
            clip_nodes,
        })
    }

    /// Collision hulls of a model, for `pmove`.
    pub fn hulls(&self, model: usize) -> BspHulls<'_> {
        BspHulls {
            point: self.hull(model, HullSize::Point),
            player: self.hull(model, HullSize::Player),
        }
    }

    pub fn hull(&self, model: usize, size: HullSize) -> Hull<'_> {
        Hull {
            nodes: match size {
                HullSize::Point => &self.point_nodes,
                HullSize::Player | HullSize::Large => &self.clip_nodes,
            },
            planes: &self.planes,
            first_node: self.models[model].head_nodes[size as usize],
        }
    }

    /// Light that falls on the floor below a point, for things that stand
    /// there. Same units as [`Bsp::lighting`].
    pub fn light_below(&self, p: [f32; 3], styles: &[f32]) -> [f32; 3] {
        const DEPTH: f32 = 2048.0;
        if self.lighting.is_empty() {
            return [128.0; 3];
        }
        let end = Vec3::new(p[0], p[1], p[2] - DEPTH);
        let node = self.models[0].head_nodes[0];
        self.light_on_line(node, Vec3(p), end, styles)
            .unwrap_or_default()
    }

    fn light_on_line(&self, node: i32, start: Vec3, end: Vec3, styles: &[f32]) -> Option<[f32; 3]> {
        if node < 0 {
            return None;
        }
        let node = &self.nodes[node as usize];
        let plane = &self.planes[node.plane as usize];
        let front = plane.normal.dot(start) - plane.dist;
        let back = plane.normal.dot(end) - plane.dist;
        let side = (front < 0.0) as usize;
        if (back < 0.0) as usize == side {
            return self.light_on_line(node.children[side], start, end, styles);
        }
        let hit = start + (end - start) * (front / (front - back));
        self.light_on_line(node.children[side], start, hit, styles)
            .or_else(|| {
                let faces = &self.faces[node.faces.clone()];
                faces.iter().find_map(|face| self.sample(face, hit, styles))
            })
            .or_else(|| self.light_on_line(node.children[side ^ 1], hit, end, styles))
    }

    fn sample(&self, face: &Face, p: Vec3, styles: &[f32]) -> Option<[f32; 3]> {
        let light = face.light.as_ref()?;
        let [column, row] = [0, 1].map(|i| {
            let [x, y, z, w] = face.tex_vecs[i];
            let texel = Vec3::new(x, y, z).dot(p) + w - light.origin[i] as f32;
            (texel >= 0.0 && texel <= (light.size[i] - 1) as f32 * 16.0)
                .then_some((texel / 16.0) as usize)
        });
        let index = light.offset + row? * light.size[0] as usize + column?;
        let layer_size = (light.size[0] * light.size[1]) as usize;
        let mut sum = [0.0; 3];
        for (layer, &style) in light.styles[..light.layers()].iter().enumerate() {
            let strength = styles.get(style as usize).copied().unwrap_or(1.0);
            let sample = self.lighting[index + layer * layer_size];
            for (sum, value) in sum.iter_mut().zip(sample) {
                *sum += f32::from(value) * strength;
            }
        }
        Some(sum)
    }

    pub fn leaf_at(&self, p: [f32; 3]) -> usize {
        let mut node = self.models[0].head_nodes[0];
        while node >= 0 {
            let n = &self.nodes[node as usize];
            let plane = &self.planes[n.plane as usize];
            let distance = plane.normal.dot(Vec3(p)) - plane.dist;
            node = n.children[(distance <= 0.0) as usize];
        }
        !node as usize
    }

    /// Leafs that a box reaches into.
    pub fn leafs_touching(&self, mins: [f32; 3], maxs: [f32; 3]) -> Vec<usize> {
        let mut leafs = Vec::new();
        let mut open = vec![self.models[0].head_nodes[0]];
        while let Some(node) = open.pop() {
            if node < 0 {
                leafs.push(!node as usize);
                continue;
            }
            let node = &self.nodes[node as usize];
            let plane = &self.planes[node.plane as usize];
            // The corners furthest along and against the normal.
            let reach = |far: bool| -> f32 {
                let corner = |i: usize| {
                    let high = (plane.normal[i] >= 0.0) == far;
                    if high { maxs[i] } else { mins[i] }
                };
                (0..3).map(|i| corner(i) * plane.normal[i]).sum()
            };
            if reach(true) >= plane.dist {
                open.push(node.children[0]);
            }
            if reach(false) <= plane.dist {
                open.push(node.children[1]);
            }
        }
        leafs
    }

    /// Leafs potentially visible from `leaf`, or `None` if everything is.
    pub fn visible_leafs(&self, leaf: usize) -> Option<Vec<usize>> {
        let count = self.models[0].vis_leafs;
        let mut input = self.visibility.get(self.leafs[leaf].vis_offset?..)?.iter();
        let mut visible = Vec::new();
        // Bit 0 is leaf 1, because leaf 0 is the solid outside.
        let mut next = 1;
        while next <= count {
            match *input.next()? {
                // A zero byte is followed by the length of the run of zeros.
                0 => next += 8 * *input.next()? as usize,
                bits => {
                    let set = (0..8).filter(|bit| bits & (1 << bit) != 0);
                    visible.extend(set.map(|bit| next + bit).filter(|&l| l <= count));
                    next += 8;
                }
            }
        }
        Some(visible)
    }
}

/// Reads the colors of a version 1 `.lit` file, three bytes per light sample.
fn lit_colors(data: &[u8], samples: usize) -> Result<&[u8]> {
    let mut r = Reader::new(data);
    if &r.array::<4>()? != b"QLIT" || r.i32()? != 1 {
        return Err(Error::invalid("unsupported .lit file"));
    }
    if data.len() - 8 != samples * 3 {
        return Err(Error::invalid(".lit file does not match the map"));
    }
    slice(data, 8, (samples * 3) as i32)
}

fn read_plane(r: &mut Reader) -> Result<Plane> {
    let normal = Vec3(r.vec3()?);
    let dist = r.f32()?;
    let axis = u8::try_from(r.i32()?).ok().filter(|&kind| kind < 3);
    Ok(Plane { normal, dist, axis })
}

fn read_textures(lump: &[u8]) -> Result<Vec<Option<Texture>>> {
    if lump.is_empty() {
        return Ok(Vec::new());
    }
    let mut r = Reader::new(lump);
    let count = r.u32()? as usize;
    let mut offsets = Reader::new(r.bytes(count.saturating_mul(4))?);
    (0..count)
        .map(|_| {
            let offset = offsets.i32()?;
            if offset == -1 {
                return Ok(None);
            }
            let data = usize::try_from(offset)
                .ok()
                .and_then(|offset| lump.get(offset..))
                .ok_or_else(|| Error::invalid("texture lies outside the map"))?;
            let mut r = Reader::new(data);
            let name = r.name::<16>()?;
            let (width, height, pixels) = (r.u32()?, r.u32()?, r.u32()?);
            if pixels == 0 {
                return Ok(None);
            }
            let sizes = 1..=MAX_TEXTURE_SIZE;
            if !sizes.contains(&width) || !sizes.contains(&height) {
                return Err(Error::invalid(format!("texture {name} has a bad size")));
            }
            let pixels = slice(data, pixels as i32, (width * height) as i32)?.to_vec();
            Ok(Some(Texture {
                name,
                width,
                height,
                pixels,
            }))
        })
        .collect()
}

fn build_face(
    raw: &RawFace,
    plane: &Plane,
    tex_info: &TexInfo,
    vertices: Vec<[f32; 3]>,
    num_textures: usize,
    light_offsets: &[usize],
) -> Result<Face> {
    if tex_info.texture >= num_textures {
        return Err(Error::invalid("texture index out of range"));
    }
    let normal = if raw.back {
        Vec3::ZERO - plane.normal
    } else {
        plane.normal
    };
    let mut face = Face {
        normal: normal.0,
        vertices,
        tex_vecs: tex_info.vecs,
        texture: tex_info.texture,
        light: None,
    };
    let Ok(offset) = usize::try_from(raw.light_offset) else {
        return Ok(face);
    };
    if tex_info.unlit || face.vertices.is_empty() || light_offsets.is_empty() {
        return Ok(face);
    }

    // Light blocks are packed, so the next one shows how much space there is.
    let next = light_offsets.partition_point(|&o| o <= offset);
    let available = light_offsets.get(next).map_or(0, |next| next - offset);
    // The original compiler measured faces in double precision, the one behind
    // the rerelease rounded to single. A coordinate right at a multiple of 16
    // then gives a different size, which would garble the whole face.
    for coordinate in [|c: f64| c, |c: f64| c as f32 as f64] {
        let light = measure_light(raw, &face, offset, coordinate)?;
        if light.layers() * (light.size[0] * light.size[1]) as usize <= available {
            face.light = Some(light);
            return Ok(face);
        }
    }
    Err(Error::invalid("light samples out of range"))
}

fn measure_light(
    raw: &RawFace,
    face: &Face,
    offset: usize,
    coordinate: impl Fn(f64) -> f64,
) -> Result<FaceLight> {
    let mut light = FaceLight {
        origin: [0; 2],
        size: [0; 2],
        styles: raw.styles,
        offset,
    };
    for (axis, vec) in face.tex_vecs.iter().enumerate() {
        let coords = face.vertices.iter().map(|v| {
            let along: f64 = (0..3).map(|i| v[i] as f64 * vec[i] as f64).sum();
            coordinate(along + vec[3] as f64)
        });
        let (min, max) = coords.fold((f64::MAX, f64::MIN), |(lo, hi), c| (lo.min(c), hi.max(c)));
        let (min, max) = ((min / 16.0).floor() as i32, (max / 16.0).ceil() as i32);
        let size = max.saturating_sub(min).saturating_add(1);
        if !(1..=MAX_LIGHT_SAMPLES).contains(&size) || min.unsigned_abs() > 1 << 24 {
            return Err(Error::invalid("face is too large"));
        }
        light.origin[axis] = min * 16;
        light.size[axis] = size as u32;
    }
    Ok(light)
}
