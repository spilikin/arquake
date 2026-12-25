//! Finds out what entities touch and what blocks them.

use formats::bsp::HullSize;
use pmove::{BoxHull, Contents, Trace, Vec3};

use crate::entity::{flag, solid};
use crate::{Ent, Model, Result, Server, WORLD};

/// How items are easier to pick up than their size suggests.
const ITEM_REACH: Vec3 = Vec3::new(15.0, 15.0, 0.0);
/// Traces stop slightly before a surface. Without a margin, entities that
/// stand next to each other would not count as touching.
const TOUCH_MARGIN: Vec3 = Vec3::new(1.0, 1.0, 1.0);
/// Missiles hit monsters within this distance.
const MISSILE_REACH: Vec3 = Vec3::new(15.0, 15.0, 15.0);

#[derive(Clone, Copy, Default, PartialEq)]
enum LinkKind {
    #[default]
    None,
    Solid,
    Trigger,
}

/// The space an entity took up when it was last linked.
#[derive(Clone, Copy, Default)]
pub(crate) struct Link {
    kind: LinkKind,
    mins: Vec3,
    maxs: Vec3,
}

impl Link {
    fn overlaps(&self, mins: Vec3, maxs: Vec3) -> bool {
        (0..3).all(|i| self.mins[i] <= maxs[i] && self.maxs[i] >= mins[i])
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clip {
    Everything,
    /// Only the map with its doors, lifts and so on.
    MapOnly,
    Missile,
}

#[derive(Clone, Copy)]
pub(crate) struct Hit {
    pub trace: Trace,
    pub ent: Option<Ent>,
}

impl Server {
    /// Updates the place of an entity in the world after it has moved.
    pub(crate) fn link(&mut self, ent: Ent, touch_triggers: bool) -> Result<()> {
        if ent == WORLD || self.is_free(ent) {
            return Ok(());
        }
        let origin = self.vec(ent, self.fields.origin);
        let margin = if self.has_flag(ent, flag::ITEM) {
            ITEM_REACH
        } else {
            TOUCH_MARGIN
        };
        let mins = origin + self.vec(ent, self.fields.mins) - margin;
        let maxs = origin + self.vec(ent, self.fields.maxs) + margin;
        self.set_vec(ent, self.fields.absmin, mins);
        self.set_vec(ent, self.fields.absmax, maxs);
        let kind = match self.solid(ent) {
            solid::NOT => LinkKind::None,
            solid::TRIGGER => LinkKind::Trigger,
            _ => LinkKind::Solid,
        };
        self.entities[ent].link = Link { kind, mins, maxs };
        if touch_triggers && kind != LinkKind::None {
            self.touch_triggers(ent)?;
        }
        Ok(())
    }

    fn touch_triggers(&mut self, ent: Ent) -> Result<()> {
        for trigger in 1..self.entities.len() {
            if self.is_free(ent) {
                break;
            }
            let link = self.entities[trigger].link;
            // A touch function can move the entity, so its box is read anew.
            let mins = self.vec(ent, self.fields.absmin);
            let maxs = self.vec(ent, self.fields.absmax);
            if trigger == ent || link.kind != LinkKind::Trigger || !link.overlaps(mins, maxs) {
                continue;
            }
            let touch = self.vm.field(trigger, self.fields.touch);
            if touch != 0 && self.solid(trigger) == solid::TRIGGER {
                self.call_nested(touch, trigger, ent)?;
            }
        }
        Ok(())
    }

    /// Like `call_with`, for calls in the middle of other QuakeC code.
    pub(crate) fn call_nested(&mut self, function: u32, this: Ent, other: Ent) -> Result<()> {
        let saved = [self.self_global, self.globals.other].map(|g| (g, self.vm.global(g)));
        let result = self.call_with(function, this, other);
        for (global, value) in saved {
            self.vm.set_global(global, value);
        }
        result
    }

    /// Two entities have run into each other.
    pub(crate) fn impact(&mut self, a: Ent, b: Ent) -> Result<()> {
        for (this, other) in [(a, b), (b, a)] {
            let touch = self.vm.field(this, self.fields.touch);
            if touch != 0 && self.solid(this) != solid::NOT {
                self.call_nested(touch, this, other)?;
            }
        }
        Ok(())
    }

    pub(crate) fn contents(&self, p: Vec3) -> Contents {
        self.map.hull(0, HullSize::Point).contents(p)
    }

    pub(crate) fn map_model(&self, ent: Ent) -> Option<usize> {
        let index = self.int(ent, self.fields.modelindex) as usize;
        match self.models.get(index) {
            Some((_, Model::Map(model))) => Some(*model),
            _ => None,
        }
    }

    fn trace_entity(&self, ent: Ent, start: Vec3, mins: Vec3, maxs: Vec3, end: Vec3) -> Hit {
        let origin = self.vec(ent, self.fields.origin);
        let model = if self.solid(ent) == solid::BSP {
            self.map_model(ent)
        } else {
            None
        };
        let mut trace = if let Some(model) = model {
            let width = maxs[0] - mins[0];
            let (size, hull_mins) = if width < 3.0 {
                (HullSize::Point, Vec3::ZERO)
            } else if width <= 32.0 {
                (HullSize::Player, Vec3::new(-16.0, -16.0, -24.0))
            } else {
                (HullSize::Large, Vec3::new(-32.0, -32.0, -24.0))
            };
            let offset = hull_mins - mins + origin;
            let hull = self.map.hull(model, size);
            let mut trace = hull.trace(start - offset, end - offset);
            trace.end = trace.end + offset;
            trace
        } else {
            let own_mins = self.vec(ent, self.fields.mins);
            let own_maxs = self.vec(ent, self.fields.maxs);
            let shape = BoxHull::new(own_mins - maxs, own_maxs - mins);
            let mut trace = shape.hull().trace(start - origin, end - origin);
            trace.end = trace.end + origin;
            trace
        };
        if trace.fraction == 1.0 {
            // Going through local coordinates has rounded the position.
            trace.end = end;
        }
        let hit = trace.fraction < 1.0 || trace.start_solid;
        Hit {
            trace,
            ent: hit.then_some(ent),
        }
    }

    /// Moves a box in a straight line until something stops it.
    pub(crate) fn trace(
        &self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        clip: Clip,
        ignore: Ent,
    ) -> Hit {
        let mut total = self.trace_entity(WORLD, start, mins, maxs, end);
        let (wide_mins, wide_maxs) = if clip == Clip::Missile {
            (MISSILE_REACH * -1.0, MISSILE_REACH)
        } else {
            (mins, maxs)
        };
        let path_mins = Vec3([0, 1, 2].map(|i| start[i].min(end[i]) + wide_mins[i] - 1.0));
        let path_maxs = Vec3([0, 1, 2].map(|i| start[i].max(end[i]) + wide_maxs[i] + 1.0));
        let ignore_is_point = self.num(ignore, self.fields.size) == 0.0;
        let ignore_owner = self.link_to(ignore, self.fields.owner);

        for (ent, info) in self.entities.iter().enumerate().skip(1) {
            if info.link.kind != LinkKind::Solid
                || ent == ignore
                || !info.link.overlaps(path_mins, path_maxs)
            {
                continue;
            }
            let solid = self.solid(ent);
            if matches!(solid, solid::NOT | solid::TRIGGER)
                || (clip == Clip::MapOnly && solid != solid::BSP)
                // Two points never meet.
                || (!ignore_is_point && self.num(ent, self.fields.size) == 0.0)
            {
                continue;
            }
            if total.trace.all_solid {
                break;
            }
            // Missiles pass through whoever fired them.
            if self.link_to(ent, self.fields.owner) == ignore || ignore_owner == ent {
                continue;
            }
            let hit = if self.has_flag(ent, flag::MONSTER) {
                self.trace_entity(ent, start, wide_mins, wide_maxs, end)
            } else {
                self.trace_entity(ent, start, mins, maxs, end)
            };
            if hit.trace.all_solid
                || hit.trace.start_solid
                || hit.trace.fraction < total.trace.fraction
            {
                let started_solid = total.trace.start_solid;
                total = Hit {
                    ent: Some(ent),
                    ..hit
                };
                total.trace.start_solid |= started_solid;
            }
        }
        total
    }

    /// Moves an entity's own box.
    pub(crate) fn trace_own(&self, ent: Ent, start: Vec3, end: Vec3, clip: Clip) -> Hit {
        let mins = self.vec(ent, self.fields.mins);
        let maxs = self.vec(ent, self.fields.maxs);
        self.trace(start, mins, maxs, end, clip, ent)
    }

    pub(crate) fn is_stuck(&self, ent: Ent) -> bool {
        let origin = self.vec(ent, self.fields.origin);
        let hit = self.trace_own(ent, origin, origin, Clip::Everything);
        hit.trace.start_solid
    }

    /// Solid entities whose space overlaps a box.
    pub(crate) fn solids_in(&self, mins: Vec3, maxs: Vec3) -> impl Iterator<Item = Ent> {
        let entities = self.entities.iter().enumerate();
        entities
            .filter(move |(_, info)| {
                info.link.kind == LinkKind::Solid && info.link.overlaps(mins, maxs)
            })
            .map(|(ent, _)| ent)
    }
}
