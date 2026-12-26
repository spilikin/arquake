use std::collections::{HashMap, VecDeque};

use pmove::Vec3;
use protocol::EntityState;
use render::Entity;

use crate::library::LEVEL_MODELS;

/// Monsters move and change their pose at this rate.
const STEP_TIME: f64 = 0.1;
/// Anything that jumps further in one step was teleported.
const MAX_STEP: f32 = 100.0;
/// More than this is only waiting if the clock is wrong.
const MAX_WAITING: usize = 64;

/// Smooths the movement of entities between the snapshots of the server.
#[derive(Default)]
pub struct Entities {
    tracks: HashMap<usize, Track>,
    pub statics: Vec<EntityState>,
    /// Snapshots from the future, with their times.
    waiting: VecDeque<(f64, Vec<EntityState>)>,
}

/// An entity as it is to be drawn.
pub struct Shown {
    pub state: EntityState,
    pub entity: Entity,
    /// Where it was drawn before.
    pub from: Vec3,
}

struct Track {
    state: EntityState,
    /// When the state was reached.
    time: f64,
    /// Pose at the beginning of the last step, for things that move in steps.
    previous: Pose,
    previous_frame: usize,
    frame_changed_at: f64,
    drawn_at: Option<Vec3>,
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

fn is_continuous(from: &EntityState, to: &EntityState) -> bool {
    from.model == to.model && (to.origin - from.origin).length() <= MAX_STEP
}

fn progress(elapsed: f64) -> f32 {
    (elapsed / STEP_TIME).clamp(0.0, 1.0) as f32
}

impl Track {
    fn new(state: EntityState, time: f64) -> Self {
        Self {
            previous: Pose::of(&state),
            time,
            previous_frame: state.frame,
            frame_changed_at: time - STEP_TIME,
            state,
            drawn_at: None,
        }
    }

    fn update(&mut self, state: EntityState, time: f64) {
        if !is_continuous(&self.state, &state) {
            *self = Self::new(state, time);
            return;
        }
        if state.frame != self.state.frame {
            self.previous_frame = self.state.frame;
            self.frame_changed_at = time;
        }
        if !state.steps {
            self.time = time;
        } else if Pose::of(&state) != Pose::of(&self.state) {
            self.previous = self.glide(time);
            self.time = time;
        }
        self.state = state;
    }

    fn glide(&self, time: f64) -> Pose {
        self.previous
            .blend(Pose::of(&self.state), progress(time - self.time))
    }

    fn pose(&self, time: f64, next: Option<(f64, &EntityState)>) -> Pose {
        if self.state.steps {
            return self.glide(time);
        }
        let now = Pose::of(&self.state);
        match next.filter(|(_, next)| is_continuous(&self.state, next)) {
            Some((until, next)) => {
                let part = (time - self.time) / (until - self.time);
                now.blend(Pose::of(next), part.clamp(0.0, 1.0) as f32)
            }
            None => now,
        }
    }
}

impl PartialEq for Pose {
    fn eq(&self, other: &Self) -> bool {
        self.origin == other.origin && self.angles == other.angles
    }
}

impl Entities {
    pub fn new(statics: Vec<EntityState>) -> Self {
        Self {
            statics,
            ..Self::default()
        }
    }

    /// Takes over a snapshot. `time` is the server's.
    pub fn add(&mut self, time: f64, states: Vec<EntityState>) {
        self.waiting.push_back((time, states));
        while self.waiting.len() > MAX_WAITING {
            self.apply_next();
        }
    }

    fn apply_next(&mut self) {
        let Some((time, states)) = self.waiting.pop_front() else {
            return;
        };
        let mut tracks = HashMap::with_capacity(states.len());
        for state in states {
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

    pub fn origin(&self, number: usize) -> Option<Vec3> {
        let track = self.tracks.get(&number)?;
        Some(track.drawn_at.unwrap_or(track.state.origin))
    }

    /// Everything as it was at a time of the server.
    pub fn at(&mut self, time: f64) -> Vec<Shown> {
        while self.waiting.front().is_some_and(|(t, _)| *t <= time) {
            self.apply_next();
        }
        let next = self.waiting.front();
        let entity = |state: &EntityState, pose: Pose, previous_frame, blend| Entity {
            model: LEVEL_MODELS + state.model,
            origin: pose.origin,
            angles: pose.angles,
            frame: state.frame,
            previous_frame,
            blend,
            skin: state.skin,
            colors: None,
            in_hand: false,
            opacity: 1.0 - f32::from(state.transparency) / 255.0,
        };
        let mut shown: Vec<Shown> = self
            .statics
            .iter()
            .map(|state| Shown {
                entity: entity(state, Pose::of(state), state.frame, 1.0),
                from: state.origin,
                state: state.clone(),
            })
            .collect();
        shown.extend(self.tracks.iter_mut().map(|(&number, track)| {
            let next = next.and_then(|(time, states)| {
                let place = states.binary_search_by_key(&number, |s| s.number).ok()?;
                Some((*time, &states[place]))
            });
            let pose = track.pose(time, next);
            let from = track.drawn_at.replace(pose.origin);
            let blend = progress(time - track.frame_changed_at);
            Shown {
                entity: entity(&track.state, pose, track.previous_frame, blend),
                from: from.unwrap_or(pose.origin),
                state: track.state.clone(),
            }
        }));
        shown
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
            steps,
            ..EntityState::default()
        }
    }

    fn x_at(entities: &mut Entities, time: f64) -> f32 {
        entities.at(time)[0].entity.origin[0]
    }

    #[test]
    fn monsters_glide_and_doors_follow_the_server() {
        let mut entities = Entities::default();
        entities.add(1.0, vec![state(0.0, true)]);
        entities.add(2.0, vec![state(8.0, true)]);
        assert_eq!(x_at(&mut entities, 2.0), 0.0);
        assert!((x_at(&mut entities, 2.05) - 4.0).abs() < 0.01);
        assert_eq!(x_at(&mut entities, 3.0), 8.0);

        let mut entities = Entities::default();
        entities.add(1.0, vec![state(0.0, false)]);
        entities.add(1.5, vec![state(8.0, false)]);
        assert_eq!(x_at(&mut entities, 1.125), 2.0);
        assert_eq!(x_at(&mut entities, 1.5), 8.0);
    }

    #[test]
    fn teleports_are_not_smoothed() {
        for steps in [true, false] {
            let mut entities = Entities::default();
            entities.add(1.0, vec![state(0.0, steps)]);
            entities.add(2.0, vec![state(900.0, steps)]);
            assert_eq!(x_at(&mut entities, 1.9), 0.0);
            assert_eq!(x_at(&mut entities, 2.0), 900.0);
        }
    }

    #[test]
    fn entities_that_are_gone_vanish_in_time() {
        let mut entities = Entities::default();
        entities.add(1.0, vec![state(0.0, false)]);
        entities.add(2.0, vec![]);
        assert_eq!(entities.at(1.5).len(), 1);
        assert!(entities.at(2.0).is_empty());
    }
}
