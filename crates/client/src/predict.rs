//! Moves the player before the server confirms it.

use formats::Bsp;
use pmove::{
    MoveVars, PLAYER_MAXS, PLAYER_MINS, PhysEnt, PlayerState, Scene, Shape, UserCmd, player_move,
};
use protocol::{EntityState, PlayerView};

use crate::library::map_part;

/// What the player can bump into.
pub struct Surroundings<'a> {
    pub map: &'a Bsp,
    /// Names of the level's models.
    pub models: &'a [String],
    pub entities: &'a [EntityState],
}

impl Surroundings<'_> {
    fn solids(&self) -> Vec<PhysEnt<'_>> {
        let solid = self.entities.iter().filter(|entity| entity.is_solid);
        solid
            .map(|entity| {
                let name = self.models.get(entity.model);
                let part = name.and_then(|name| map_part(name));
                let shape = match part.filter(|&part| part < self.map.models.len()) {
                    Some(part) => Shape::Bsp(self.map.hulls(part)),
                    None => Shape::Box {
                        mins: PLAYER_MINS,
                        maxs: PLAYER_MAXS,
                    },
                };
                PhysEnt {
                    origin: entity.origin,
                    shape,
                }
            })
            .collect()
    }

    /// Runs commands the way the server will. Returns the state after each.
    pub fn run<'c>(
        &self,
        player: &PlayerView,
        commands: impl Iterator<Item = &'c UserCmd>,
    ) -> Vec<PlayerView> {
        let mut commands = commands.peekable();
        if commands.peek().is_none() {
            return Vec::new();
        }
        let solids = self.solids();
        let scene = Scene {
            world: self.map.hulls(0),
            ents: &solids,
        };
        let vars = MoveVars {
            gravity: player.gravity,
            max_speed: player.max_speed,
            ent_gravity: player.own_gravity,
            ..Default::default()
        };
        let mut player = *player;
        let step = |cmd: &UserCmd| {
            if !player.can_move {
                return player;
            }
            let mut state = PlayerState {
                origin: player.origin,
                angles: cmd.angles,
                velocity: player.velocity,
                old_buttons: player.old_buttons,
                water_jump_time: player.water_jump_time,
                dead: player.health <= 0,
                spectator: player.is_flying,
            };
            let result = player_move(&mut state, cmd, &vars, &scene);
            player.origin = state.origin;
            player.velocity = state.velocity;
            player.old_buttons = state.old_buttons;
            player.water_jump_time = state.water_jump_time;
            player.on_ground = result.ground.is_some();
            player
        };
        commands.map(step).collect()
    }
}
