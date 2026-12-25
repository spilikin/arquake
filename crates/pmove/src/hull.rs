// Derived from QuakeWorld's pmovetst.c, Copyright (C) 1996-1997 Id Software, Inc.

use crate::math::Vec3;

/// Keeps impact points slightly off the plane so the next trace starts outside.
const DIST_EPSILON: f64 = 0.03125;

/// What fills a BSP leaf. The values are those stored in BSP files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contents(pub i32);

impl Contents {
    pub const EMPTY: Self = Self(-1);
    pub const SOLID: Self = Self(-2);
    pub const WATER: Self = Self(-3);
    pub const SLIME: Self = Self(-4);
    pub const LAVA: Self = Self(-5);
    pub const SKY: Self = Self(-6);

    /// Everything numbered from water down counts as liquid, sky included.
    pub(crate) fn is_liquid(self) -> bool {
        self.0 <= Self::WATER.0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Plane {
    pub normal: Vec3,
    pub dist: f32,
    /// Set for planes whose normal is a positive unit axis.
    pub axis: Option<u8>,
}

impl Plane {
    fn distance(&self, p: Vec3) -> f32 {
        match self.axis {
            Some(axis) => p[axis as usize] - self.dist,
            None => self.normal.dot(p) - self.dist,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ClipNode {
    pub plane: u32,
    /// Front and back child. Negative values are [`Contents`].
    pub children: [i32; 2],
}

/// A clipping tree borrowed from a loaded BSP.
///
/// Out of range node or plane indices panic, so a BSP loader has to validate them.
#[derive(Clone, Copy, Debug)]
pub struct Hull<'a> {
    pub nodes: &'a [ClipNode],
    pub planes: &'a [Plane],
    pub first_node: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct Trace {
    /// The whole line lies in solid.
    pub all_solid: bool,
    pub start_solid: bool,
    /// The line passes through air.
    pub in_open: bool,
    /// The line passes through a liquid or the sky.
    pub in_water: bool,
    pub fraction: f32,
    pub end: Vec3,
    pub normal: Vec3,
}

impl Trace {
    /// State before anything has been tested.
    pub(crate) fn unobstructed(end: Vec3) -> Self {
        Self {
            all_solid: true,
            start_solid: false,
            in_open: false,
            in_water: false,
            fraction: 1.0,
            end,
            normal: Vec3::ZERO,
        }
    }
}

impl Hull<'_> {
    pub fn contents(&self, p: Vec3) -> Contents {
        self.contents_from(self.first_node, p)
    }

    fn contents_from(&self, mut num: i32, p: Vec3) -> Contents {
        while num >= 0 {
            let node = &self.nodes[num as usize];
            let behind = self.planes[node.plane as usize].distance(p) < 0.0;
            num = node.children[behind as usize];
        }
        Contents(num)
    }

    pub fn trace(&self, start: Vec3, end: Vec3) -> Trace {
        let mut trace = Trace::unobstructed(end);
        self.trace_into(start, end, &mut trace);
        trace
    }

    pub(crate) fn trace_into(&self, start: Vec3, end: Vec3, trace: &mut Trace) {
        self.check(self.first_node, 0.0, 1.0, start, end, trace);
    }

    /// Returns false once the impact point has been found.
    fn check(
        &self,
        mut num: i32,
        p1f: f32,
        p2f: f32,
        p1: Vec3,
        p2: Vec3,
        trace: &mut Trace,
    ) -> bool {
        let (node, plane, t1, t2) = loop {
            if num < 0 {
                if Contents(num) == Contents::SOLID {
                    trace.start_solid = true;
                } else {
                    trace.all_solid = false;
                    if Contents(num) == Contents::EMPTY {
                        trace.in_open = true;
                    } else {
                        trace.in_water = true;
                    }
                }
                return true;
            }
            let node = &self.nodes[num as usize];
            let plane = &self.planes[node.plane as usize];
            let t1 = plane.distance(p1);
            let t2 = plane.distance(p2);
            if t1 >= 0.0 && t2 >= 0.0 {
                num = node.children[0];
            } else if t1 < 0.0 && t2 < 0.0 {
                num = node.children[1];
            } else {
                break (node, plane, t1, t2);
            }
        };

        let side = (t1 < 0.0) as usize;
        let near = t1 as f64
            + if side == 1 {
                DIST_EPSILON
            } else {
                -DIST_EPSILON
            };
        let mut frac = ((near / (t1 - t2) as f64) as f32).clamp(0.0, 1.0);
        let split = |frac: f32| (p1f + (p2f - p1f) * frac, p1 + (p2 - p1) * frac);
        let (mut midf, mut mid) = split(frac);

        if !self.check(node.children[side], p1f, midf, p1, mid, trace) {
            return false;
        }

        let far = node.children[side ^ 1];
        if self.contents_from(far, mid) != Contents::SOLID {
            return self.check(far, midf, p2f, mid, p2, trace);
        }

        if trace.all_solid {
            return false;
        }

        trace.normal = if side == 0 {
            plane.normal
        } else {
            Vec3::ZERO - plane.normal
        };

        // The epsilon can still leave the point inside another solid.
        while self.contents(mid) == Contents::SOLID {
            frac = (frac as f64 - 0.1) as f32;
            if frac < 0.0 {
                break;
            }
            (midf, mid) = split(frac);
        }

        trace.fraction = midf;
        trace.end = mid;
        false
    }
}
