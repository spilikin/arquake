use std::collections::HashMap;

use pmove::Vec3;
use render::Entity;
use server::EntityState;

/// Monsters move and change their pose at this rate.
const STEP_TIME: f64 = 0.1;
/// Anything that jumps further in one step was teleported.
const MAX_STEP: f32 = 100.0;

/// Smooths the movement of entities between the steps of the server.
#[derive(Default)]
pub struct Entities {
    tracks: HashMap<usize, Track>,
    statics: Vec<EntityState>,
}

struct Track {
    state: EntityState,
    previous: Pose,
    /// When the last step began, for things that move in steps.
    stepped_at: f64,
    previous_frame: usize,
    frame_changed_at: f64,
}

#[derive(Clone, Copy)]
struct Pose {
    origin: Vec3,
    angles: Vec3,
}

impl Pose {
    fn of(state: &EntityState) -> Self {
        Self {
            origin: state.origin,
            angles: state.angles,
        }
    }

    fn blend(self, to: Self, amount: f32) -> Self {
        // The short way around.
        let turn = |i: usize| (to.angles[i] - self.angles[i] + 180.0).rem_euclid(360.0) - 180.0;
        Self {
            origin: self.origin + (to.origin - self.origin) * amount,
            angles: self.angles + Vec3([0, 1, 2].map(turn)) * amount,
        }
    }
}

impl Track {
    fn new(state: EntityState, time: f64) -> Self {
        Self {
            previous: Pose::of(&state),
            stepped_at: time,
            previous_frame: state.frame,
            frame_changed_at: time - STEP_TIME,
            state,
        }
    }

    fn update(&mut self, state: EntityState, time: f64) {
        let jumped = (state.origin - self.state.origin).length() > MAX_STEP;
        if state.model != self.state.model || jumped {
            *self = Self::new(state, time);
            return;
        }
        if state.frame != self.state.frame {
            self.previous_frame = self.state.frame;
            self.frame_changed_at = time;
        }
        if !state.steps {
            self.previous = Pose::of(&self.state);
        } else if state.origin != self.state.origin || state.angles != self.state.angles {
            self.previous = self.pose(time, 1.0);
            self.stepped_at = time;
        }
        self.state = state;
    }

    fn pose(&self, time: f64, blend: f32) -> Pose {
        let amount = if self.state.steps {
            progress(time - self.stepped_at)
        } else {
            blend
        };
        self.previous.blend(Pose::of(&self.state), amount)
    }
}

fn progress(elapsed: f64) -> f32 {
    (elapsed / STEP_TIME).clamp(0.0, 1.0) as f32
}

impl Entities {
    /// Takes over the state after a step of the server.
    pub fn update(&mut self, states: impl Iterator<Item = EntityState>, time: f64) {
        self.statics.clear();
        let mut tracks = HashMap::with_capacity(self.tracks.len());
        for state in states {
            if state.number == 0 {
                self.statics.push(state);
                continue;
            }
            let number = state.number;
            let track = match self.tracks.remove(&number) {
                Some(mut track) => {
                    track.update(state, time);
                    track
                }
                None => Track::new(state, time),
            };
            tracks.insert(number, track);
        }
        self.tracks = tracks;
    }

    /// `time` is the time to show, `blend` the progress from the step before
    /// the last to the last one.
    pub fn at(&self, time: f64, blend: f32) -> Vec<Entity> {
        let entity = |state: &EntityState, pose: Pose, previous_frame, blend| Entity {
            model: state.model,
            origin: pose.origin,
            angles: pose.angles,
            frame: state.frame,
            previous_frame,
            blend,
            skin: state.skin,
            in_hand: false,
        };
        let statics = self
            .statics
            .iter()
            .map(|state| entity(state, Pose::of(state), state.frame, 1.0));
        let moving = self.tracks.values().map(|track| {
            let frame_blend = progress(time - track.frame_changed_at);
            let pose = track.pose(time, blend);
            entity(&track.state, pose, track.previous_frame, frame_blend)
        });
        statics.chain(moving).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(x: f32, steps: bool) -> EntityState {
        EntityState {
            number: 5,
            model: 1,
            origin: Vec3::new(x, 0.0, 0.0),
            angles: Vec3::ZERO,
            frame: 0,
            skin: 0,
            steps,
        }
    }

    fn x_at(entities: &Entities, time: f64, blend: f32) -> f32 {
        entities.at(time, blend)[0].origin[0]
    }

    #[test]
    fn monsters_glide_and_doors_follow_the_server() {
        let mut entities = Entities::default();
        entities.update([state(0.0, true)].into_iter(), 1.0);
        entities.update([state(8.0, true)].into_iter(), 2.0);
        assert_eq!(x_at(&entities, 2.0, 0.0), 0.0);
        assert!((x_at(&entities, 2.05, 0.0) - 4.0).abs() < 0.01);
        assert_eq!(x_at(&entities, 3.0, 0.0), 8.0);

        let mut entities = Entities::default();
        entities.update([state(0.0, false)].into_iter(), 1.0);
        entities.update([state(8.0, false)].into_iter(), 1.013);
        assert_eq!(x_at(&entities, 1.013, 0.25), 2.0);
    }

    #[test]
    fn teleports_are_not_smoothed() {
        let mut entities = Entities::default();
        entities.update([state(0.0, true)].into_iter(), 1.0);
        entities.update([state(900.0, true)].into_iter(), 2.0);
        assert_eq!(x_at(&entities, 2.0, 0.0), 900.0);
    }
}
