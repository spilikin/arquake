//! Detailed models of the rerelease (MD5 version 10): a mesh that is moved by a
//! skeleton. They stand beside the original models and have the same frames.

use std::collections::HashMap;
use std::str::FromStr;

use crate::{Error, Picture, Result};

const MAX_JOINTS: usize = 256;
const MAX_FRAMES: usize = 4096;
const MAX_VERTICES: usize = 65536;
const MAX_WEIGHTS: usize = 1 << 18;
/// Vertices in all frames together. The largest model of the game has 190,000.
const MAX_POSE_VERTICES: usize = 1 << 22;
/// Triangles that meet at a sharper angle keep a visible edge.
const SMOOTH_COSINE: f32 = 0.5;

pub struct Md5 {
    pub skin_size: [u32; 2],
    /// Palette indices. Each skin has one image or several, which take turns.
    pub skins: Vec<Vec<Vec<u8>>>,
    /// Position of each vertex in the skin, from 0 to 1.
    pub texels: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
    /// All vertices in each frame.
    pub poses: Vec<Vec<Vertex>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// Splits the text into words, quoted names and brackets.
struct Words<'a> {
    rest: &'a str,
}

impl<'a> Words<'a> {
    fn new(data: &'a [u8]) -> Result<Self> {
        let rest = str::from_utf8(data).map_err(|_| Error::invalid("model is not a text"))?;
        let mut words = Self { rest };
        words.expect("MD5Version")?;
        words.expect("10")?;
        words.expect("commandline")?;
        words.next()?;
        Ok(words)
    }

    fn next(&mut self) -> Result<&'a str> {
        let mut rest = self.rest.trim_start();
        while rest.starts_with("//") {
            rest = rest.split_once('\n').map_or("", |(_, rest)| rest);
            rest = rest.trim_start();
        }
        let is_bracket = |c| matches!(c, '(' | ')' | '{' | '}');
        let (word, rest) = if let Some(quoted) = rest.strip_prefix('"') {
            quoted
                .split_once('"')
                .ok_or_else(|| Error::invalid("unfinished name in a model"))?
        } else if rest.starts_with(is_bracket) {
            rest.split_at(1)
        } else if rest.is_empty() {
            return Err(Error::invalid("unexpected end of a model"));
        } else {
            let end = rest.find(|c: char| c.is_whitespace() || is_bracket(c));
            rest.split_at(end.unwrap_or(rest.len()))
        };
        self.rest = rest;
        Ok(word)
    }

    fn expect(&mut self, expected: &str) -> Result<()> {
        let word = self.next()?;
        if word == expected {
            Ok(())
        } else {
            Err(Error::invalid(format!(
                "model with {word} instead of {expected}"
            )))
        }
    }

    fn number<T: FromStr>(&mut self) -> Result<T> {
        let word = self.next()?;
        word.parse()
            .map_err(|_| Error::invalid(format!("model with {word} instead of a number")))
    }

    fn float(&mut self) -> Result<f32> {
        let value: f32 = self.number()?;
        if value.is_finite() {
            Ok(value)
        } else {
            Err(Error::invalid("number is not finite"))
        }
    }

    fn floats<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut values = [0.0; N];
        self.expect("(")?;
        for value in &mut values {
            *value = self.float()?;
        }
        self.expect(")")?;
        Ok(values)
    }

    /// A named count.
    fn count(&mut self, name: &str, max: usize) -> Result<usize> {
        self.expect(name)?;
        let value = self.number()?;
        if (1..=max).contains(&value) {
            Ok(value)
        } else {
            Err(Error::invalid(format!("model with {name} {value}")))
        }
    }
}

type Vector = [f32; 3];

fn add(a: Vector, b: Vector) -> Vector {
    [0, 1, 2].map(|i| a[i] + b[i])
}

fn scale(a: Vector, factor: f32) -> Vector {
    a.map(|v| v * factor)
}

fn dot(a: Vector, b: Vector) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(a: Vector) -> Vector {
    scale(a, 1.0 / dot(a, a).sqrt().max(1e-12))
}

#[derive(Clone, Copy)]
struct Joint {
    position: Vector,
    /// Unit quaternion, the real part last.
    turn: [f32; 4],
}

impl Joint {
    /// Files leave out the real part, which is never positive.
    fn new(position: Vector, [x, y, z]: Vector) -> Self {
        let real = (1.0 - x * x - y * y - z * z).max(0.0).sqrt();
        Self {
            position,
            turn: [x, y, z, -real],
        }
    }

    fn turn(&self, v: Vector) -> Vector {
        let [x, y, z, w] = self.turn;
        let axis = [x, y, z];
        let t = scale(cross(axis, v), 2.0);
        add(v, add(scale(t, w), cross(axis, t)))
    }

    fn turn_back(&self, v: Vector) -> Vector {
        let [x, y, z, w] = self.turn;
        let turn = [-x, -y, -z, w];
        Self { turn, ..*self }.turn(v)
    }

    fn place(&self, v: Vector) -> Vector {
        add(self.position, self.turn(v))
    }

    /// From a place relative to `parent` to one in the model.
    fn attached_to(&self, parent: &Self) -> Self {
        let ([ax, ay, az, aw], [bx, by, bz, bw]) = (parent.turn, self.turn);
        Self {
            position: parent.place(self.position),
            turn: [
                aw * bx + ax * bw + ay * bz - az * by,
                aw * by - ax * bz + ay * bw + az * bx,
                aw * bz + ax * by - ay * bx + az * bw,
                aw * bw - ax * bx - ay * by - az * bz,
            ],
        }
    }
}

/// Pulls a vertex along with a joint.
struct Weight {
    joint: usize,
    share: f32,
    position: Vector,
}

struct Mesh {
    joints: Vec<Joint>,
    texels: Vec<[f32; 2]>,
    /// Weights of each vertex.
    vertices: Vec<Vec<Weight>>,
    triangles: Vec<[u32; 3]>,
}

fn parse_mesh(data: &[u8]) -> Result<Mesh> {
    let mut words = Words::new(data)?;
    let num_joints = words.count("numJoints", MAX_JOINTS)?;
    // Several meshes would need a skin each. No model of the game has them.
    words.count("numMeshes", 1)?;
    words.expect("joints")?;
    words.expect("{")?;
    let mut joints = Vec::new();
    for _ in 0..num_joints {
        words.next()?;
        words.number::<i32>()?;
        joints.push(Joint::new(words.floats()?, words.floats()?));
    }
    words.expect("}")?;

    words.expect("mesh")?;
    words.expect("{")?;
    words.expect("shader")?;
    words.next()?;
    let mut texels = Vec::new();
    let mut ranges = Vec::new();
    for _ in 0..words.count("numverts", MAX_VERTICES)? {
        words.expect("vert")?;
        words.number::<usize>()?;
        texels.push(words.floats()?);
        ranges.push((words.number::<usize>()?, words.number::<usize>()?));
    }
    let mut triangles = Vec::new();
    for _ in 0..words.count("numtris", MAX_VERTICES)? {
        words.expect("tri")?;
        words.number::<usize>()?;
        let corners = [words.number()?, words.number()?, words.number()?];
        if corners.iter().any(|&c: &u32| c as usize >= texels.len()) {
            return Err(Error::invalid("model vertex out of range"));
        }
        triangles.push(corners);
    }
    let mut weights = Vec::new();
    for _ in 0..words.count("numweights", MAX_WEIGHTS)? {
        words.expect("weight")?;
        words.number::<usize>()?;
        let joint = words.number()?;
        if joint >= num_joints {
            return Err(Error::invalid("model joint out of range"));
        }
        weights.push((joint, words.float()?, words.floats()?));
    }
    words.expect("}")?;

    let vertices = ranges.iter().map(|&(first, len)| {
        // More would let a small file fill the memory.
        let range = (len <= MAX_JOINTS).then(|| first..first.saturating_add(len));
        let weights = range
            .and_then(|range| weights.get(range))
            .ok_or_else(|| Error::invalid("model weight out of range"))?;
        let weights = weights.iter().map(|&(joint, share, position)| Weight {
            joint,
            share,
            position,
        });
        Ok(weights.collect())
    });
    Ok(Mesh {
        vertices: vertices.collect::<Result<_>>()?,
        joints,
        texels,
        triangles,
    })
}

/// The joints in every frame.
fn parse_animation(data: &[u8], num_joints: usize) -> Result<Vec<Vec<Joint>>> {
    let mut words = Words::new(data)?;
    let num_frames = words.count("numFrames", MAX_FRAMES)?;
    if words.count("numJoints", MAX_JOINTS)? != num_joints {
        return Err(Error::invalid("animation of another model"));
    }
    words.expect("frameRate")?;
    words.float()?;
    words.expect("numAnimatedComponents")?;
    let num_values: usize = words.number()?;
    if num_values > num_joints * 6 {
        return Err(Error::invalid("animation with too many values"));
    }

    words.expect("hierarchy")?;
    words.expect("{")?;
    let mut hierarchy = Vec::new();
    for number in 0..num_joints {
        words.next()?;
        let parent: i32 = words.number()?;
        let (animated, first): (u32, usize) = (words.number()?, words.number()?);
        let values = (animated & 63).count_ones() as usize;
        if parent >= number as i32 || first > num_values || values > num_values - first {
            return Err(Error::invalid("animation with a wrong joint"));
        }
        hierarchy.push((usize::try_from(parent).ok(), animated, first));
    }
    words.expect("}")?;
    words.expect("bounds")?;
    while words.next()? != "}" {}

    words.expect("baseframe")?;
    words.expect("{")?;
    let mut base: Vec<[f32; 6]> = Vec::new();
    for _ in 0..num_joints {
        let ([x, y, z], [a, b, c]) = (words.floats()?, words.floats()?);
        base.push([x, y, z, a, b, c]);
    }
    words.expect("}")?;

    let mut frames = Vec::new();
    for _ in 0..num_frames {
        words.expect("frame")?;
        words.number::<usize>()?;
        words.expect("{")?;
        let values = (0..num_values).map(|_| words.float());
        let values = values.collect::<Result<Vec<_>>>()?;
        words.expect("}")?;
        let mut joints: Vec<Joint> = Vec::new();
        for (&(parent, animated, first), &(mut place)) in hierarchy.iter().zip(&base) {
            let mut values = values[first..].iter();
            for (i, part) in place.iter_mut().enumerate() {
                if animated & (1 << i) != 0 {
                    *part = *values.next().expect("counted above");
                }
            }
            let [x, y, z, a, b, c] = place;
            let joint = Joint::new([x, y, z], [a, b, c]);
            joints.push(parent.map_or(joint, |parent| joint.attached_to(&joints[parent])));
        }
        frames.push(joints);
    }
    Ok(frames)
}

impl Mesh {
    /// Normals in the pose of the mesh file, which stores none. Vertices are
    /// doubled where the skin has a seam, so those at one place are averaged.
    fn normals(&self) -> Vec<Vector> {
        let positions: Vec<Vector> = self
            .vertices
            .iter()
            .map(|weights| blend(weights, |w| self.joints[w.joint].place(w.position)))
            .collect();
        let mut own = vec![[0.0; 3]; positions.len()];
        for corners in &self.triangles {
            let [a, b, c] = corners.map(|corner| positions[corner as usize]);
            let normal = cross(add(c, scale(a, -1.0)), add(b, scale(a, -1.0)));
            for &corner in corners {
                own[corner as usize] = add(own[corner as usize], normal);
            }
        }
        let place = |position: &Vector| position.map(|v| (v * 64.0).round() as i32);
        let mut places: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
        for (i, position) in positions.iter().enumerate() {
            places.entry(place(position)).or_default().push(i);
        }
        let average = |i: usize| {
            let normal = normalize(own[i]);
            let close = places[&place(&positions[i])]
                .iter()
                .map(|&other| own[other]);
            let close = close.filter(|&other| dot(normalize(other), normal) > SMOOTH_COSINE);
            normalize(close.fold([0.0; 3], add))
        };
        (0..positions.len()).map(average).collect()
    }
}

fn blend(weights: &[Weight], part: impl Fn(&Weight) -> Vector) -> Vector {
    let parts = weights
        .iter()
        .map(|weight| scale(part(weight), weight.share));
    parts.fold([0.0; 3], add)
}

impl Md5 {
    /// Without an animation, the model has the one pose of the mesh. `skins`
    /// are pictures of the same size.
    pub fn parse(mesh: &[u8], animation: Option<&[u8]>, skins: &[Vec<Vec<u8>>]) -> Result<Self> {
        let mut skin_size = None;
        let mut read_image = |data: &Vec<u8>| {
            let picture = Picture::parse(data)?;
            if *skin_size.get_or_insert(picture.size) != picture.size {
                return Err(Error::invalid("model with skins of different sizes"));
            }
            Ok(picture.pixels)
        };
        let skins: Vec<Vec<_>> = skins
            .iter()
            .map(|images| images.iter().map(&mut read_image).collect())
            .collect::<Result<_>>()?;
        let skin_size = skin_size.ok_or_else(|| Error::invalid("model without a skin"))?;
        if skins.iter().any(Vec::is_empty) {
            return Err(Error::invalid("model with an empty skin"));
        }

        let mesh = parse_mesh(mesh)?;
        let frames = match animation {
            Some(data) => parse_animation(data, mesh.joints.len())?,
            None => vec![mesh.joints.clone()],
        };
        if frames.len() * mesh.vertices.len() > MAX_POSE_VERTICES {
            return Err(Error::invalid("model with too many frames"));
        }
        // Each joint takes its share of the normal along.
        let normals: Vec<Vec<Vector>> = mesh
            .normals()
            .iter()
            .zip(&mesh.vertices)
            .map(|(&normal, weights)| {
                let joints = weights.iter().map(|w| &mesh.joints[w.joint]);
                joints.map(|joint| joint.turn_back(normal)).collect()
            })
            .collect();
        let pose = |joints: &Vec<Joint>| {
            let vertices = mesh.vertices.iter().zip(&normals);
            let vertices = vertices.map(|(weights, normals)| {
                let shares = weights.iter().zip(normals);
                let normal = shares.fold([0.0; 3], |sum, (weight, &normal)| {
                    add(sum, scale(joints[weight.joint].turn(normal), weight.share))
                });
                Vertex {
                    position: blend(weights, |w| joints[w.joint].place(w.position)),
                    normal: normalize(normal),
                }
            });
            vertices.collect()
        };
        Ok(Self {
            skin_size,
            skins,
            texels: mesh.texels,
            triangles: mesh.triangles,
            poses: frames.iter().map(pose).collect(),
        })
    }
}
