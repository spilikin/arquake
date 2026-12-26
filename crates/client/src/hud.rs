//! Status bar, results and scores, laid out like the original.
//!
//! Derived from Quake's sbar.c, Copyright (C) 1996-1997 Id Software, Inc.

use protocol::{Mode, items};

use crate::game::{Ending, Status};
use crate::library::Library;
use crate::messages::Messages;
use crate::pictures::{CHAR, Canvas, Font};

const WIDTH: f32 = 320.0;
const BAR_HEIGHT: f32 = 24.0;
const WEAPONS: [&str; 7] = [
    "shotgun", "sshotgun", "nailgun", "snailgun", "rlaunch", "srlaunch", "lightng",
];
const POWERS: [&str; 6] = [
    "sb_key1",
    "sb_key2",
    "sb_invis",
    "sb_invuln",
    "sb_suit",
    "sb_quad",
];
/// Pictures per second while a new weapon blinks, and for how long.
const BLINK_RATE: f64 = 10.0;
const BLINKS: usize = 10;
const FACE_TIME: f64 = 0.2;
const LOW_HEALTH: i32 = 25;
const LOW_AMMO: i32 = 10;
/// Letters of a story that appear per second.
const STORY_SPEED: f64 = 24.0;

pub fn draw(
    canvas: &mut Canvas,
    library: &Library,
    status: &Status,
    show_scores: bool,
    show_speed: bool,
) {
    if let Some(ending) = status.ending {
        return draw_ending(canvas, library, status, ending);
    }
    draw_bar(canvas, status);
    if show_speed {
        let y = canvas.height - 2.0 * BAR_HEIGHT - 2.0 * CHAR;
        canvas.text_centered(&format!("{:.0}", status.speed), y, Font::White);
    }
    if show_scores || (status.player.health <= 0 && status.mode == Mode::Deathmatch) {
        match status.mode {
            Mode::Single => draw_totals(canvas, status),
            _ => draw_scores(canvas, library, status),
        }
    }
}

/// The plus sign of the font, like in QuakeWorld.
pub fn draw_crosshair(canvas: &mut Canvas) {
    let [x, y] = [canvas.width, canvas.height].map(|size| (size - CHAR) / 2.0);
    canvas.glyph(b'+', x, y);
}

pub fn draw_messages(canvas: &mut Canvas, messages: &Messages, time: f64) {
    for (i, line) in messages.log(time).enumerate() {
        canvas.text(line, CHAR, i as f32 * CHAR + 2.0, Font::White);
    }
    if let Some(text) = messages.centered(time) {
        let y = (canvas.height * 0.35).floor();
        canvas.text_centered(text, y, Font::White);
    }
}

fn draw_bar(canvas: &mut Canvas, status: &Status) {
    let player = status.player;
    let left = canvas.centered(WIDTH);
    let top = canvas.height - BAR_HEIGHT;
    let has = |item: u32| player.items & item != 0;

    canvas.picture("ibar", left, top - BAR_HEIGHT);
    let row = top - 16.0;
    for (i, name) in WEAPONS.iter().enumerate() {
        let item = items::SHOTGUN << i;
        if !has(item) {
            continue;
        }
        let blinks = ((status.time - status.item_times[i]) * BLINK_RATE) as usize;
        let prefix = match blinks {
            0..BLINKS => format!("inva{}", blinks % 5 + 1),
            _ if player.active_weapon == item => "inv2".into(),
            _ => "inv".into(),
        };
        canvas.picture(&format!("{prefix}_{name}"), left + i as f32 * 24.0, row);
    }
    // The bar has no place for the weapons of the expansions.
    let extra = [
        ("mjolnir", items::MJOLNIR, 0.0),
        ("laser", items::LASER_CANNON, 144.0),
    ];
    for (name, item, x) in extra.into_iter().filter(|(_, item, _)| has(*item)) {
        const PICTURE_HEIGHT: f32 = 26.0;
        let is_active = player.active_weapon == item;
        let name = format!("weapons/ui_h_weapon_{name}_{}", 1 + u8::from(is_active));
        canvas.picture(&name, left + x, top - BAR_HEIGHT - PICTURE_HEIGHT);
    }
    for (i, &ammo) in player.ammo_stock.iter().enumerate() {
        for (j, digit) in format!("{:3}", ammo.clamp(0, 999)).bytes().enumerate() {
            // The font has small digits for this from here on.
            const SMALL_ZERO: u8 = 18;
            if digit != b' ' {
                let x = left + (6 * i + 1 + j) as f32 * CHAR - 2.0;
                canvas.glyph(digit - b'0' + SMALL_ZERO, x, top - BAR_HEIGHT);
            }
        }
    }
    for (i, name) in POWERS.iter().enumerate() {
        if has(items::KEY_SILVER << i) {
            canvas.picture(name, left + 192.0 + i as f32 * 16.0, row);
        }
    }
    for i in 0..4u8 {
        if has(items::FIRST_RUNE << i) {
            let x = left + WIDTH - 32.0 + f32::from(i) * 8.0;
            canvas.picture(&format!("sb_sigil{}", i + 1), x, row);
        }
    }

    canvas.picture("sbar", left, top);
    if has(items::INVULNERABILITY) {
        canvas.number(666, left + 24.0, top, 3, true);
        canvas.picture("disc", left, top);
    } else {
        canvas.number(
            player.armor,
            left + 24.0,
            top,
            3,
            player.armor <= LOW_HEALTH,
        );
        let kinds = [items::ARMOR_GREEN, items::ARMOR_YELLOW, items::ARMOR_RED];
        if let Some(i) = kinds.iter().rposition(|&kind| has(kind)) {
            canvas.picture(&format!("sb_armor{}", i + 1), left, top);
        }
    }
    canvas.picture(&face(status), left + 112.0, top);
    let health = player.health.max(0);
    canvas.number(health, left + 136.0, top, 3, health <= LOW_HEALTH);
    let kinds = ["shells", "nails", "rocket", "cells"];
    if let Some(i) = (0..kinds.len()).find(|i| has(items::SHELLS << i)) {
        canvas.picture(&format!("sb_{}", kinds[i]), left + 224.0, top);
    }
    canvas.number(player.ammo, left + 248.0, top, 3, player.ammo <= LOW_AMMO);
}

fn face(status: &Status) -> String {
    let has = |item: u32| status.player.items & item != 0;
    if has(items::INVISIBILITY) && has(items::INVULNERABILITY) {
        "face_inv2".into()
    } else if has(items::QUAD) {
        "face_quad".into()
    } else if has(items::INVISIBILITY) {
        "face_invis".into()
    } else if has(items::INVULNERABILITY) {
        "face_invul2".into()
    } else {
        let number = 5 - (status.player.health / 20).clamp(0, 4);
        let is_hurt = status.time - status.hurt_at < FACE_TIME;
        format!("face{}{number}", if is_hurt { "_p" } else { "" })
    }
}

fn draw_ending(canvas: &mut Canvas, library: &Library, status: &Status, ending: &Ending) {
    if let Some((since, text)) = &ending.text {
        let letters = ((status.time - since) * STORY_SPEED) as usize;
        canvas.picture_centered("finale", 16.0);
        // Centered as a whole, so that lines do not move while they appear.
        let mut left = letters;
        for (i, line) in text.lines().enumerate() {
            let x = canvas.centered(line.chars().count() as f32 * CHAR);
            let part: String = line.chars().take(left).collect();
            canvas.text(&part, x, 56.0 + i as f32 * CHAR, Font::White);
            left = left.saturating_sub(line.chars().count());
        }
        return;
    }
    if status.mode == Mode::Deathmatch {
        return draw_scores(canvas, library, status);
    }
    let left = canvas.centered(WIDTH);
    let top = ((canvas.height - 200.0) / 2.0).floor().max(0.0);
    canvas.picture("complete", left + 64.0, top + 24.0);
    canvas.picture("inter", left, top + 56.0);

    let totals = &ending.totals;
    let row = top + 64.0;
    canvas.number((totals.seconds / 60) as i32, left + 160.0, row, 3, false);
    canvas.picture("num_colon", left + 234.0, row);
    let seconds = totals.seconds % 60;
    canvas.picture(&format!("num_{}", seconds / 10), left + 246.0, row);
    canvas.picture(&format!("num_{}", seconds % 10), left + 266.0, row);
    for (i, [found, all]) in [totals.secrets, totals.monsters].into_iter().enumerate() {
        let row = top + 104.0 + i as f32 * 40.0;
        canvas.number(found as i32, left + 160.0, row, 3, false);
        canvas.picture("num_slash", left + 232.0, row);
        canvas.number(all as i32, left + 240.0, row, 3, false);
    }
}

fn draw_totals(canvas: &mut Canvas, status: &Status) {
    let totals = &status.totals;
    let text = format!(
        "{}\n\nmonsters {} of {}\nsecrets {} of {}\ntime {}:{:02}",
        status.title,
        totals.monsters[0],
        totals.monsters[1],
        totals.secrets[0],
        totals.secrets[1],
        totals.seconds / 60,
        totals.seconds % 60
    );
    canvas.text_centered(&text, (canvas.height * 0.25).floor(), Font::White);
}

fn draw_scores(canvas: &mut Canvas, library: &Library, status: &Status) {
    canvas.picture_centered("ranking", 8.0);
    let left = canvas.centered(36.0 * CHAR);
    for (i, score) in status.scores.iter().enumerate() {
        let info = score.info;
        let y = 40.0 + i as f32 * (CHAR + 2.0);
        let [shirt, pants] = [info.shirt, info.pants].map(|row| cloth_color(library, row));
        canvas.fill([left, y, 40.0, 4.0], shirt);
        canvas.fill([left, y + 4.0, 40.0, 4.0], pants);
        canvas.text(&format!("{:3}", score.frags), left + 8.0, y, Font::White);
        if score.player == status.own {
            canvas.glyph(16, left, y);
            canvas.glyph(17, left + 32.0, y);
        }
        canvas.text(&info.name, left + 48.0, y, Font::White);
        if let Some(ping) = score.ping {
            let way = if ping.is_relayed { "relay" } else { "direct" };
            let text = format!("{:4} ms {way}", ping.milliseconds.min(9999));
            canvas.text(&text, left + 22.0 * CHAR, y, Font::Bronze);
        }
    }
}

/// The color that represents a palette row.
pub fn cloth_color(library: &Library, row: u8) -> [f32; 4] {
    let [r, g, b] = library.palette().rgb(row * 16 + 8);
    [r, g, b, 255].map(|c| f32::from(c) / 255.0)
}
