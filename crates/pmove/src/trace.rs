// Derived from QuakeWorld's pmovetst.c, Copyright (C) 1996-1997 Id Software, Inc.

use crate::hull::{ClipNode, Contents, Hull, Plane, Trace};
use crate::math::Vec3;

pub const PLAYER_MINS: Vec3 = Vec3::new(-16.0, -16.0, -24.0);
pub const PLAYER_MAXS: Vec3 = Vec3::new(16.0, 16.0, 32.0);

/// The two hulls of a BSP model that player movement needs.
#[derive(Clone, Copy, Debug)]
pub struct BspHulls<'a> {
    /// Hull 0, for point contents.
    pub point: Hull<'a>,
    /// Hull 1, expanded by the player's bounding box.
    pub player: Hull<'a>,
}

#[derive(Clone, Copy, Debug)]
pub enum Shape<'a> {
    Bsp(BspHulls<'a>),
    Box { mins: Vec3, maxs: Vec3 },
}

/// A solid entity near the player.
#[derive(Clone, Copy, Debug)]
pub struct PhysEnt<'a> {
    pub origin: Vec3,
    pub shape: Shape<'a>,
}

/// Everything the player can collide with during one move.
#[derive(Clone, Copy, Debug)]
pub struct Scene<'a> {
    pub world: BspHulls<'a>,
    pub ents: &'a [PhysEnt<'a>],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contact {
    World,
    /// Index into [`Scene::ents`].
    Entity(usize),
}

pub(crate) struct PlayerTrace {
    pub trace: Trace,
    pub contact: Option<Contact>,
}

impl PlayerTrace {
    pub fn is_stuck(&self) -> bool {
        self.trace.start_solid || self.trace.all_solid
    }
}

const BOX_NODES: [ClipNode; 6] = {
    let mut nodes = [ClipNode {
        plane: 0,
        children: [Contents::EMPTY.0; 2],
    }; 6];
    let mut i = 0;
    while i < 6 {
        nodes[i].plane = i as u32;
        nodes[i].children[(i & 1) ^ 1] = if i == 5 {
            Contents::SOLID.0
        } else {
            i as i32 + 1
        };
        i += 1;
    }
    nodes
};

fn box_planes(mins: Vec3, maxs: Vec3) -> [Plane; 6] {
    std::array::from_fn(|i| {
        let axis = i >> 1;
        let mut normal = Vec3::ZERO;
        normal[axis] = 1.0;
        Plane {
            normal,
            dist: if i & 1 == 0 { maxs[axis] } else { mins[axis] },
            axis: Some(axis as u8),
        }
    })
}

impl Shape<'_> {
    fn with_player_hull<R>(&self, f: impl FnOnce(&Hull) -> R) -> R {
        match self {
            Shape::Bsp(hulls) => f(&hulls.player),
            Shape::Box { mins, maxs } => f(&Hull {
                nodes: &BOX_NODES,
                planes: &box_planes(*mins - PLAYER_MAXS, *maxs - PLAYER_MINS),
                first_node: 0,
            }),
        }
    }
}

impl<'a> Scene<'a> {
    fn solids(&self) -> impl Iterator<Item = (Contact, PhysEnt<'a>)> {
        let world = PhysEnt {
            origin: Vec3::ZERO,
            shape: Shape::Bsp(self.world),
        };
        let ents = self.ents.iter().enumerate();
        std::iter::once((Contact::World, world))
            .chain(ents.map(|(i, ent)| (Contact::Entity(i), *ent)))
    }

    pub(crate) fn point_contents(&self, p: Vec3) -> Contents {
        self.world.point.contents(p)
    }

    pub(crate) fn player_fits(&self, pos: Vec3) -> bool {
        self.solids().all(|(_, ent)| {
            ent.shape
                .with_player_hull(|hull| hull.contents(pos - ent.origin))
                != Contents::SOLID
        })
    }

    pub(crate) fn trace_player(&self, start: Vec3, end: Vec3) -> PlayerTrace {
        let mut total = PlayerTrace {
            trace: Trace {
                all_solid: false,
                start_solid: false,
                fraction: 1.0,
                end,
                normal: Vec3::ZERO,
            },
            contact: None,
        };

        for (contact, ent) in self.solids() {
            let mut trace = Trace {
                all_solid: true,
                start_solid: false,
                fraction: 1.0,
                end,
                normal: Vec3::ZERO,
            };
            ent.shape.with_player_hull(|hull| {
                hull.trace(start - ent.origin, end - ent.origin, &mut trace)
            });

            if trace.all_solid {
                trace.start_solid = true;
            }
            if trace.start_solid {
                trace.fraction = 0.0;
            }
            if trace.fraction < total.trace.fraction {
                trace.end = trace.end + ent.origin;
                total = PlayerTrace {
                    trace,
                    contact: Some(contact),
                };
            }
        }
        total
    }
}
