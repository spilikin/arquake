//! What a map contains before any game logic runs.
//!
//! Start positions follow QuakeWorld's QuakeC, Copyright (C) 1996-1997 Id
//! Software, Inc.

use formats::Bsp;
use formats::entities::Entity;
use pmove::{MoveVars, PhysEnt, Shape, Vec3, angle_vectors};

/// Entities further away than this cannot be reached in one command.
const REACH: f32 = 256.0;
/// The original protocol allows 32 solids, one of them the world.
const MAX_SOLIDS: usize = 31;

/// Light animations from world.qc. Letters run from `a`, dark, to `z`.
const LIGHT_STYLES: [&str; 12] = [
    "m",
    "mmnmmommommnonmmonqnmmo",
    "abcdefghijklmnopqrstuvwxyzyxwvutsrqponmlkjihgfedcba",
    "mmmmmaaaaammmmmaaaaaabcdefgabcdefg",
    "mamamamamama",
    "jklmnopqrstuvwxyzyxwvutsrqponmlkj",
    "nmonqnmomnmomomno",
    "mmmaaaabcdefgmmmmaaaammmaamm",
    "mmmaaammmaaammmabcdefaaaammmmabcdefmmmaaaa",
    "aaaaaaaazzzzzzzz",
    "mmamammmmammamamaaamammma",
    "abcdefghijklmnopqrrqponmlkjihgfedcba",
];
/// Styles from here on belong to lights that a button can switch.
const FIRST_SWITCHABLE: usize = 32;

struct BrushModel {
    model: usize,
    origin: Vec3,
    solid: bool,
}

pub struct Level {
    pub bsp: Bsp,
    models: Vec<BrushModel>,
    switched_off: [bool; render::NUM_LIGHT_STYLES],
}

fn has_flag(entity: &Entity, flag: i32) -> bool {
    entity.number("spawnflags").unwrap_or(0.0) as i32 & flag != 0
}

fn vector(entity: &Entity, key: &str) -> Vec3 {
    Vec3(entity.vector(key).unwrap_or_default())
}

/// Direction of `angle`, where -1 is up and -2 is down.
fn move_direction(entity: &Entity) -> Vec3 {
    match entity.number("angle").unwrap_or(0.0) {
        -1.0 => Vec3::new(0.0, 0.0, 1.0),
        -2.0 => Vec3::new(0.0, 0.0, -1.0),
        yaw => angle_vectors(Vec3::new(0.0, yaw, 0.0)).0,
    }
}

impl Level {
    pub fn new(bsp: Bsp) -> Self {
        let models = bsp
            .entities
            .iter()
            .filter_map(|entity| brush_model(&bsp, entity))
            .collect();
        let mut switched_off = [false; render::NUM_LIGHT_STYLES];
        for light in bsp
            .entities
            .iter()
            .filter(|e| e.class().starts_with("light"))
        {
            let style = light.number("style").unwrap_or(0.0) as usize;
            if (FIRST_SWITCHABLE..switched_off.len()).contains(&style) && has_flag(light, 1) {
                switched_off[style] = true;
            }
        }
        Self {
            bsp,
            models,
            switched_off,
        }
    }

    pub fn title(&self) -> &str {
        let world = self.bsp.entities.first();
        world.and_then(|e| e.get("message")).unwrap_or("")
    }

    /// Origin and view angles of a new player.
    pub fn spawn_point(&self) -> (Vec3, Vec3) {
        let spot = ["info_player_start", "info_player_deathmatch"]
            .iter()
            .find_map(|class| self.bsp.entities.iter().find(|e| e.class() == *class));
        spot.map_or((Vec3::ZERO, Vec3::ZERO), |spot| {
            let yaw = spot.number("angle").unwrap_or(0.0);
            (
                vector(spot, "origin") + Vec3::new(0.0, 0.0, 1.0),
                Vec3::new(0.0, yaw, 0.0),
            )
        })
    }

    pub fn visible_models(&self) -> Vec<(usize, Vec3)> {
        self.models.iter().map(|m| (m.model, m.origin)).collect()
    }

    /// Solid brush models near `position`.
    pub fn solids_near(&self, position: Vec3) -> Vec<PhysEnt<'_>> {
        let near = |m: &&BrushModel| {
            let model = &self.bsp.models[m.model];
            (0..3).all(|i| {
                let p = position[i] - m.origin[i];
                p >= model.mins[i] - REACH && p <= model.maxs[i] + REACH
            })
        };
        self.models
            .iter()
            .filter(|m| m.solid)
            .filter(near)
            .take(MAX_SOLIDS)
            .map(|m| PhysEnt {
                origin: m.origin,
                shape: Shape::Bsp(self.bsp.hulls(m.model)),
            })
            .collect()
    }

    /// Whether a position is far below everything in the map.
    pub fn is_below(&self, position: Vec3) -> bool {
        position[2] < self.bsp.models[0].mins[2] - 1024.0
    }

    pub fn move_vars(&self) -> MoveVars {
        MoveVars::default()
    }

    pub fn light_styles(&self, time: f64) -> [f32; render::NUM_LIGHT_STYLES] {
        let step = (time * 10.0) as usize;
        std::array::from_fn(|style| {
            if self.switched_off[style] {
                return 0.0;
            }
            let letters = LIGHT_STYLES.get(style).unwrap_or(&"m").as_bytes();
            f32::from(letters[step % letters.len()] - b'a') * 22.0 / 256.0
        })
    }
}

fn brush_model(bsp: &Bsp, entity: &Entity) -> Option<BrushModel> {
    let class = entity.class();
    let model: usize = entity.get("model")?.strip_prefix('*')?.parse().ok()?;
    // Episode gates only appear once the player owns the episode's rune.
    if class.starts_with("trigger_") || class == "func_episodegate" {
        return None;
    }
    let bounds = bsp.models.get(model)?;
    // The engine grows model bounds by one unit, and QuakeC relies on it.
    let margin = Vec3::new(1.0, 1.0, 1.0);
    let mins = Vec3(bounds.mins) - margin;
    let size = Vec3(bounds.maxs) + margin - mins;

    let mut origin = vector(entity, "origin");
    match class {
        "func_door" if has_flag(entity, 1) => {
            let direction = move_direction(entity);
            let lip = entity.number("lip").filter(|&l| l != 0.0).unwrap_or(8.0);
            origin = origin + direction * (direction.dot(size).abs() - lip);
        }
        "func_plat" if entity.get("targetname").is_none() => {
            let height = entity.number("height").filter(|&h| h != 0.0);
            origin[2] -= height.unwrap_or(size[2] - 8.0);
        }
        "func_train" => {
            let target = entity.get("target")?;
            let mut entities = bsp.entities.iter();
            let corner = entities.find(|e| e.get("targetname") == Some(target))?;
            origin = vector(corner, "origin") - mins;
        }
        _ => {}
    }
    Some(BrushModel {
        model,
        origin,
        solid: class != "func_illusionary",
    })
}
