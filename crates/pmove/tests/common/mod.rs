//! Builds small collision worlds out of convex brushes.

// Each test binary compiles its own copy and uses a different subset.
#![allow(dead_code)]

use pmove::{BspHulls, ClipNode, Contents, Hull, PLAYER_MAXS, PLAYER_MINS, Plane, Vec3};

pub struct Brush {
    /// Outward normal and distance of each side.
    sides: Vec<(Vec3, f32)>,
    contents: Contents,
}

impl Brush {
    pub fn solid_box(mins: [f32; 3], maxs: [f32; 3]) -> Self {
        let mut sides = Vec::new();
        for axis in 0..3 {
            let mut normal = Vec3::ZERO;
            normal[axis] = 1.0;
            sides.push((normal, maxs[axis]));
            sides.push((Vec3::ZERO - normal, -mins[axis]));
        }
        Self {
            sides,
            contents: Contents::SOLID,
        }
    }

    /// Cuts the brush with the plane through `point`, keeping the back side.
    pub fn cut(mut self, normal: [f32; 3], point: [f32; 3]) -> Self {
        let normal = Vec3(normal).normalize().0;
        self.sides.push((normal, normal.dot(Vec3(point))));
        self
    }

    pub fn moved_by(mut self, offset: Vec3) -> Self {
        for (normal, dist) in &mut self.sides {
            *dist += normal.dot(offset);
        }
        self
    }

    pub fn filled_with(mut self, contents: Contents) -> Self {
        self.contents = contents;
        self
    }
}

pub struct World {
    pub planes: Vec<Plane>,
    pub point_nodes: Vec<ClipNode>,
    pub player_nodes: Vec<ClipNode>,
}

impl World {
    /// Earlier brushes win where brushes overlap.
    pub fn new(brushes: &[Brush]) -> Self {
        let mut planes = Vec::new();
        let point_nodes = chain(brushes.iter(), &mut planes, |_| 0.0);
        // Map compilers leave liquids out of the player hull.
        let solids = brushes.iter().filter(|b| b.contents == Contents::SOLID);
        let player_nodes = chain(solids, &mut planes, |normal| {
            (0..3)
                .map(|i| (-normal[i] * PLAYER_MINS[i]).max(-normal[i] * PLAYER_MAXS[i]))
                .sum()
        });
        Self {
            planes,
            point_nodes,
            player_nodes,
        }
    }

    pub fn hulls(&self) -> BspHulls<'_> {
        let hull = |nodes| Hull {
            nodes,
            planes: &self.planes,
            first_node: 0,
        };
        BspHulls {
            point: hull(&self.point_nodes),
            player: hull(&self.player_nodes),
        }
    }
}

/// One node per brush side. Being outside any side leads to the next brush.
fn chain<'a>(
    brushes: impl Iterator<Item = &'a Brush>,
    planes: &mut Vec<Plane>,
    expansion: impl Fn(Vec3) -> f32,
) -> Vec<ClipNode> {
    let brushes: Vec<_> = brushes.collect();
    let mut nodes = Vec::new();
    for (i, brush) in brushes.iter().enumerate() {
        let next_brush = if i + 1 == brushes.len() {
            Contents::EMPTY.0
        } else {
            (nodes.len() + brush.sides.len()) as i32
        };
        for (j, &(normal, dist)) in brush.sides.iter().enumerate() {
            let inside = if j + 1 == brush.sides.len() {
                brush.contents.0
            } else {
                nodes.len() as i32 + 1
            };
            let dist = dist + expansion(normal);
            // BSP planes point along the positive axis, so flip negative ones.
            let axis = (0..3).find(|&k| normal[k].abs() == 1.0);
            let flip = axis.is_some_and(|k| normal[k] < 0.0);
            let (plane, children) = if flip {
                let normal = Vec3::ZERO - normal;
                (
                    Plane {
                        normal,
                        dist: -dist,
                        axis: None,
                    },
                    [inside, next_brush],
                )
            } else {
                (
                    Plane {
                        normal,
                        dist,
                        axis: None,
                    },
                    [next_brush, inside],
                )
            };
            nodes.push(ClipNode {
                plane: planes.len() as u32,
                children,
            });
            planes.push(Plane {
                axis: axis.map(|k| k as u8),
                ..plane
            });
        }
    }
    nodes
}
