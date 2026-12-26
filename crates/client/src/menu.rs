//! The menus, with the original pictures.
//!
//! Layout derived from Quake's menu.c, Copyright (C) 1996-1997 Id Software,
//! Inc.

use internet::Invitation;
use protocol::{Mode, PlayerInfo};
use winit::keyboard::KeyCode;

use crate::audio::OwnSound;
use crate::campaign::{Campaigns, Expansion, MAIN, describe_size, title};
use crate::client::wrap;
use crate::gamedata::Wanted;
use crate::hud::cloth_color;
use crate::pictures::{CHAR, Canvas, Font};
use crate::settings::{ACTIONS, Button, Settings};
use crate::update::{State, Version};

pub const NUM_SLOTS: usize = 12;
const NUM_HELP_PAGES: usize = 6;
const NUM_COLORS: u8 = 14;
const MAX_ADDRESS: usize = 120;
const MAX_NAME: usize = 15;

const WIDTH: f32 = 320.0;
const HEIGHT: f32 = 200.0;
/// Distance of the large items.
const LARGE_ROW: f32 = 20.0;
/// Rows of a list that are visible at once.
const LIST_ROWS: usize = 17;
const HOSTING_ROWS: usize = 9;
const PASTE_HINT: &str = if cfg!(target_os = "macos") {
    "Command V pastes, Enter joins"
} else {
    "Control V pastes, Enter joins"
};

const DEATHMATCH_MAPS: [&str; 7] = ["dm1", "dm2", "dm3", "dm4", "dm5", "dm6", "e1m7"];
const FREE_DEATHMATCH_MAPS: [&str; 4] = ["e1m1", "e1m2", "e1m5", "e1m7"];
const COOP_MAPS: [&str; 5] = ["start", "e1m1", "e2m1", "e3m1", "e4m1"];
const FREE_COOP_MAPS: [&str; 2] = ["start", "e1m1"];
const PLAYER_LIMITS: [usize; 4] = [2, 4, 8, 16];
const FRAG_LIMITS: [u32; 5] = [0, 10, 20, 50, 100];
/// Place of the updates among the options.
const UPDATES_ROW: usize = 12;
const DATA_ROW: usize = 13;
const TIME_LIMITS: [u32; 5] = [0, 5, 10, 20, 30];

/// What the menu wants from the rest of the program.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Close,
    /// With this campaign.
    NewGame(&'static str),
    Load(usize),
    Save(usize),
    Join(String),
    Host(HostChoice),
    /// Copy the invitation.
    Invite,
    RenewInvitation,
    RemoveGuest(usize),
    /// The settings were changed.
    Apply,
    ResetSettings,
    /// Take another copy of Quake or add an expansion.
    ChooseData(Wanted),
    RemoveData,
    RemoveExpansion(&'static Expansion),
    CheckUpdates,
    InstallUpdate,
    /// Start the version that was installed.
    Restart,
    Quit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HostChoice {
    pub campaign: &'static str,
    pub mode: Mode,
    pub map: String,
    pub max_players: usize,
    pub frag_limit: u32,
    pub time_limit: u32,
    pub is_on_internet: bool,
}

/// The game that others can join.
pub struct Hosting {
    /// Whether friends can find it over the internet. Nothing if they are not
    /// meant to.
    pub is_online: Option<bool>,
    /// Numbers and names.
    pub guests: Vec<(usize, String)>,
}

/// A saved game, for people.
pub struct Slot {
    pub text: String,
    /// Name of its campaign.
    pub campaign: String,
}

/// What the menu needs to know.
pub struct Context<'a> {
    pub campaigns: &'a Campaigns,
    pub settings: &'a mut Settings,
    pub slots: &'a [Option<Slot>],
    pub can_save: bool,
    pub hosting: Option<Hosting>,
    /// Nothing if this program cannot update itself.
    pub update: Option<&'a State>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Main,
    Single,
    Campaign,
    Load,
    Save,
    Multi,
    Join,
    Host,
    Hosting,
    Setup,
    Options,
    Keys,
    Data,
    RemoveData,
    RemoveExpansion(&'static Expansion),
    ResetSettings,
    Updates,
    Restart,
    Help,
    Quit,
}

pub struct Menu {
    page: Page,
    /// The selected row of each page that was left, to return to it.
    path: Vec<(Page, usize)>,
    row: usize,
    /// Number of the selected value for the first rows of [`HOST_ROWS`].
    host: [usize; 6],
    help_page: usize,
    address: String,
    player: PlayerInfo,
    /// The next button is for the selected action.
    is_binding: bool,
    notice: Option<String>,
    pub sounds: Vec<OwnSound>,
}

impl Menu {
    pub fn new(settings: &Settings) -> Self {
        Self {
            page: Page::Main,
            path: Vec::new(),
            row: 0,
            host: [0, 0, 0, 1, 0, 0],
            help_page: 0,
            address: settings.address.clone(),
            player: settings.player.clone(),
            is_binding: false,
            notice: None,
            sounds: Vec::new(),
        }
    }

    pub fn with_notice(settings: &Settings, notice: String) -> Self {
        Self {
            notice: Some(notice),
            ..Self::new(settings)
        }
    }

    /// Opens the page to join a game with everything filled in.
    pub fn for_invitation(settings: &Settings, invitation: &Invitation) -> Self {
        Self {
            page: Page::Join,
            path: vec![(Page::Main, 1), (Page::Multi, 0)],
            address: invitation.to_string(),
            ..Self::new(settings)
        }
    }

    pub fn for_settings(settings: &Settings) -> Self {
        Self {
            page: Page::Options,
            path: vec![(Page::Main, 2)],
            ..Self::new(settings)
        }
    }

    pub fn for_updates(settings: &Settings) -> Self {
        Self {
            page: Page::Updates,
            path: vec![(Page::Main, 2), (Page::Options, UPDATES_ROW)],
            ..Self::new(settings)
        }
    }

    pub fn notify(&mut self, notice: &str) {
        self.notice = Some(notice.into());
    }

    fn rows(&self, ctx: &Context) -> usize {
        match self.page {
            Page::Main => 5,
            Page::Single | Page::Multi | Page::Updates => 3,
            Page::Campaign => campaigns(ctx).len(),
            Page::Data => data_lines(ctx)
                .iter()
                .filter(|line| line.1.is_some())
                .count(),
            Page::Load | Page::Save => NUM_SLOTS,
            Page::Join => 1 + ctx.settings.recent.len(),
            Page::Quit
            | Page::Help
            | Page::RemoveData
            | Page::RemoveExpansion(_)
            | Page::ResetSettings
            | Page::Restart => 1,
            Page::Host => host_rows(ctx).len(),
            Page::Hosting => hosting_rows(ctx).len(),
            Page::Setup => 4,
            Page::Options => DATA_ROW + 1,
            Page::Keys => ACTIONS.len(),
        }
    }

    fn open(&mut self, page: Page) {
        self.path.push((self.page, self.row));
        self.page = page;
        self.row = 0;
        self.sounds.push(OwnSound::MenuSelect);
    }

    fn back(&mut self, ctx: &mut Context) -> Option<Request> {
        self.sounds.push(OwnSound::MenuSelect);
        let request = match self.page {
            Page::Main => Some(Request::Close),
            Page::Setup => {
                self.player = std::mem::take(&mut self.player).cleaned();
                ctx.settings.player = self.player.clone();
                Some(Request::Apply)
            }
            Page::Options | Page::Keys | Page::Updates => Some(Request::Apply),
            _ => None,
        };
        if let Some((page, row)) = self.path.pop() {
            (self.page, self.row) = (page, row);
        }
        request
    }

    /// Handles a pressed button. `text` is what it types.
    pub fn press(
        &mut self,
        button: Button,
        text: Option<&str>,
        ctx: &mut Context,
    ) -> Option<Request> {
        if self.notice.take().is_some() {
            return None;
        }
        if self.is_binding {
            self.is_binding = false;
            if button != Button::Key(KeyCode::Escape) {
                ctx.settings.bind(ACTIONS[self.row].0, button);
            }
            return None;
        }
        let is_question = matches!(
            self.page,
            Page::Quit
                | Page::RemoveData
                | Page::RemoveExpansion(_)
                | Page::ResetSettings
                | Page::Restart
        );
        if is_question && button == Button::Key(KeyCode::KeyY) {
            return self.select(ctx);
        }
        if self.edit(button, text) {
            return None;
        }
        let rows = self.rows(ctx);
        // Guests can leave while the list is open.
        self.row = self.row.min(rows - 1);
        let mut step = |by: usize| {
            self.row = (self.row + by) % rows;
            self.sounds.push(OwnSound::MenuMove);
        };
        match button {
            Button::Key(KeyCode::Escape) | Button::MouseRight => return self.back(ctx),
            Button::Key(KeyCode::ArrowDown) | Button::WheelDown => step(1),
            Button::Key(KeyCode::ArrowUp) | Button::WheelUp => step(rows - 1),
            Button::Key(KeyCode::ArrowLeft) => self.change(-1, ctx),
            Button::Key(KeyCode::ArrowRight) => self.change(1, ctx),
            Button::Key(KeyCode::Backspace | KeyCode::Delete) if self.page == Page::Keys => {
                ctx.settings.unbind(ACTIONS[self.row].0);
            }
            Button::Key(KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space)
            | Button::MouseLeft => return self.select(ctx),
            _ => {}
        }
        None
    }

    /// Types into the selected field, if there is one.
    fn edit(&mut self, button: Button, text: Option<&str>) -> bool {
        let (field, max) = match (self.page, self.row) {
            (Page::Join, 0) => (&mut self.address, MAX_ADDRESS),
            (Page::Setup, 0) => (&mut self.player.name, MAX_NAME),
            _ => return false,
        };
        if button == Button::Key(KeyCode::Backspace) {
            field.pop();
            return true;
        }
        let typed = text.unwrap_or("").chars();
        let typed: Vec<char> = typed.filter(|c| (' '..='~').contains(c)).collect();
        for &c in &typed {
            if field.len() < max {
                field.push(c);
            }
        }
        !typed.is_empty()
    }

    /// Puts a copied text into the selected field.
    pub fn paste(&mut self, text: &str) {
        if self.page == Page::Join {
            self.row = 0;
            self.address = match Invitation::find(text) {
                Some(invitation) => invitation.to_string(),
                None => text.trim().chars().take(MAX_ADDRESS).collect(),
            };
        } else {
            self.edit(Button::MouseMiddle, Some(text));
        }
    }

    fn select(&mut self, ctx: &mut Context) -> Option<Request> {
        let pages = match self.page {
            Page::Main => &[
                Page::Single,
                Page::Multi,
                Page::Options,
                Page::Help,
                Page::Quit,
            ][..],
            Page::Multi if ctx.hosting.is_some() => &[Page::Join, Page::Hosting, Page::Setup][..],
            Page::Multi => &[Page::Join, Page::Host, Page::Setup][..],
            Page::Single if self.row > 0 => &[Page::Single, Page::Load, Page::Save][..],
            Page::Options if self.row == 0 => &[Page::Keys][..],
            Page::Options if self.row == UPDATES_ROW => {
                self.open(Page::Updates);
                return None;
            }
            Page::Options if self.row == DATA_ROW => {
                self.open(Page::Data);
                return None;
            }
            Page::Single if campaigns(ctx).len() > 1 => &[Page::Campaign][..],
            _ => &[],
        };
        if let Some(&page) = pages.get(self.row) {
            if page == Page::Save && !ctx.can_save {
                self.notice = Some("You can only save while\nyou play alone.".into());
            } else {
                self.open(page);
            }
            return None;
        }
        let request = match self.page {
            Page::Single => Request::NewGame(MAIN),
            Page::Campaign => Request::NewGame(campaigns(ctx).swap_remove(self.row)),
            Page::Load => {
                ctx.slots.get(self.row)?.as_ref()?;
                Request::Load(self.row)
            }
            Page::Save => Request::Save(self.row),
            Page::Join if self.row > 0 => {
                Request::Join(ctx.settings.recent.get(self.row - 1)?.1.clone())
            }
            Page::Join if self.address.trim().is_empty() => return None,
            Page::Join => Request::Join(self.address.trim().into()),
            Page::Host if host_rows(ctx)[self.row] == HostRow::Begin => {
                Request::Host(self.host_choice(ctx))
            }
            Page::Hosting => match hosting_rows(ctx).swap_remove(self.row).2 {
                Some(request) => request,
                None => {
                    self.open(Page::Host);
                    return None;
                }
            },
            Page::Quit => Request::Quit,
            Page::Data => {
                let mut items = data_lines(ctx).into_iter().filter_map(|line| line.1);
                match items.nth(self.row)? {
                    DataItem::Choose(wanted) => Request::ChooseData(wanted),
                    DataItem::Open(page) => {
                        self.open(page);
                        return None;
                    }
                }
            }
            Page::RemoveData => Request::RemoveData,
            Page::RemoveExpansion(expansion) => {
                self.back(ctx);
                Request::RemoveExpansion(expansion)
            }
            Page::Updates if self.row == 0 => match ctx.update? {
                State::Checking | State::Installing(_) => return None,
                State::Available(_) => Request::InstallUpdate,
                State::Installed(_) => {
                    self.open(Page::Restart);
                    return None;
                }
                _ => Request::CheckUpdates,
            },
            Page::Restart => Request::Restart,
            Page::ResetSettings => {
                self.back(ctx);
                Request::ResetSettings
            }
            Page::Setup if self.row == 3 => return self.back(ctx),
            Page::Keys => {
                self.is_binding = true;
                return None;
            }
            _ => {
                self.change(1, ctx);
                return None;
            }
        };
        self.sounds.push(OwnSound::MenuSelect);
        Some(request)
    }

    fn campaign(&self, ctx: &Context) -> &'static str {
        let all = campaigns(ctx);
        // An expansion may have been removed since.
        all[self.host[HostRow::Campaign as usize].min(all.len() - 1)]
    }

    fn maps(&self, ctx: &Context) -> &'static [&'static str] {
        let is_deathmatch = self.host[HostRow::Mode as usize] == 1;
        if let Some(expansion) = Expansion::find(self.campaign(ctx)) {
            return match is_deathmatch {
                true => expansion.deathmatch_maps,
                false => expansion.coop_maps,
            };
        }
        match (is_deathmatch, ctx.campaigns.main.is_registered) {
            (true, true) => &DEATHMATCH_MAPS,
            (true, false) => &FREE_DEATHMATCH_MAPS,
            (false, true) => &COOP_MAPS,
            (false, false) => &FREE_COOP_MAPS,
        }
    }

    fn host_choice(&self, ctx: &Context) -> HostChoice {
        let [_, mode, map, players, frags, time] = self.host;
        let maps = self.maps(ctx);
        HostChoice {
            campaign: self.campaign(ctx),
            mode: [Mode::Coop, Mode::Deathmatch][mode],
            map: maps[map.min(maps.len() - 1)].into(),
            max_players: PLAYER_LIMITS[players],
            frag_limit: FRAG_LIMITS[frags],
            time_limit: TIME_LIMITS[time],
            is_on_internet: ctx.settings.internet,
        }
    }

    /// Changes the value in the selected row.
    fn change(&mut self, by: isize, ctx: &mut Context) {
        let turn = |value: usize, len: usize| (value as isize + by).rem_euclid(len as isize);
        let slide = |value: &mut f32, step: f32, from: f32, to: f32| {
            let steps = ((*value - from) / step).round() + by as f32;
            *value = (from + steps * step).clamp(from, to);
        };
        let row = self.row;
        match self.page {
            Page::Host => {
                let lens = [
                    campaigns(ctx).len(),
                    2,
                    self.maps(ctx).len(),
                    PLAYER_LIMITS.len(),
                    FRAG_LIMITS.len(),
                    TIME_LIMITS.len(),
                ];
                match host_rows(ctx)[row] {
                    HostRow::Begin => return,
                    HostRow::Reach => ctx.settings.internet = !ctx.settings.internet,
                    value => {
                        let row = value as usize;
                        self.host[row] = turn(self.host[row], lens[row]) as usize;
                        if [HostRow::Campaign, HostRow::Mode].contains(&value) {
                            self.host[HostRow::Map as usize] = 0;
                        }
                    }
                }
            }
            Page::Setup if row == 1 || row == 2 => {
                let color = if row == 1 {
                    &mut self.player.shirt
                } else {
                    &mut self.player.pants
                };
                *color = turn(usize::from(*color), usize::from(NUM_COLORS)) as u8;
            }
            Page::Options => {
                let s = &mut *ctx.settings;
                match row {
                    1 => slide(&mut s.sensitivity, 0.5, 0.5, 15.0),
                    2 => s.invert_mouse = !s.invert_mouse,
                    3 => s.always_run = !s.always_run,
                    4 => slide(&mut s.volume, 0.1, 0.0, 1.0),
                    5 => slide(&mut s.music, 0.1, 0.0, 1.0),
                    6 => slide(&mut s.brightness, 0.1, 0.0, 1.0),
                    7 => slide(&mut s.fov, 5.0, 60.0, 130.0),
                    8 => s.modern_light = !s.modern_light,
                    9 => s.show_speed = !s.show_speed,
                    10 => s.show_crosshair = !s.show_crosshair,
                    11 => s.fullscreen = !s.fullscreen,
                    _ => return,
                }
            }
            Page::Updates if row == 1 => ctx.settings.check_updates = !ctx.settings.check_updates,
            Page::Updates if row == 2 => ctx.settings.betas = !ctx.settings.betas,
            Page::Help => {
                self.help_page = turn(self.help_page, NUM_HELP_PAGES) as usize;
            }
            _ => return,
        }
        self.sounds.push(OwnSound::MenuMove);
    }

    pub fn draw(&self, canvas: &mut Canvas, ctx: &Context, time: f64) {
        let mut pen = Pen {
            left: canvas.centered(WIDTH),
            top: ((canvas.height - HEIGHT) / 2.0).floor().max(0.0),
            canvas,
            time,
        };
        if let Some(notice) = &self.notice {
            return pen.message(notice);
        }
        match self.page {
            Page::Main => {
                pen.large("ttl_main", "mainmenu", self.row);
                let text = match ctx.update {
                    Some(State::Available(version)) => {
                        format!("New version {version}, see options")
                    }
                    _ => String::new(),
                };
                pen.text(&text, 24.0, 184, Font::White);
            }
            Page::Single => pen.large("ttl_sgl", "sp_menu", self.row),
            Page::Campaign => {
                pen.title("ttl_sgl");
                for (i, campaign) in campaigns(ctx).into_iter().enumerate() {
                    pen.text(title(campaign), 88.0, 56 + 16 * i as i32, Font::White);
                }
                pen.cursor(72.0, 56 + 16 * self.row as i32);
            }
            Page::Multi => pen.large("p_multi", "mp_menu", self.row),
            Page::Load | Page::Save => {
                pen.title(if self.page == Page::Load {
                    "p_load"
                } else {
                    "p_save"
                });
                for i in 0..NUM_SLOTS {
                    let slot = ctx.slots.get(i).and_then(Option::as_ref);
                    let text = slot.map_or("- empty -", |slot| &slot.text);
                    pen.text(text, 56.0, 32 + 8 * i as i32, Font::Bronze);
                }
                if let Some(Some(slot)) = ctx.slots.get(self.row) {
                    pen.text(&slot.campaign, 56.0, 40 + 8 * NUM_SLOTS as i32, Font::White);
                }
                pen.cursor(40.0, 32 + 8 * self.row as i32);
            }
            Page::Join => {
                pen.title("p_multi");
                pen.text("Invitation or address", 24.0, 40, Font::Bronze);
                pen.field(&self.address, 24.0, 56, 32, self.row == 0);
                let hint = match Invitation::find(&self.address) {
                    Some(_) => "Enter joins your friend",
                    None => PASTE_HINT,
                };
                pen.text(hint, 24.0, 72, Font::White);
                let recent = &ctx.settings.recent;
                if !recent.is_empty() {
                    pen.text("Joined before", 24.0, 96, Font::Bronze);
                }
                for (i, (name, address)) in recent.iter().enumerate() {
                    let place = match Invitation::find(address) {
                        Some(_) => "internet",
                        None => address,
                    };
                    let line = format!("{name:15} {place:.18}");
                    pen.text(&line, 24.0, 112 + 8 * i as i32, Font::White);
                }
                if self.row > 0 {
                    pen.cursor(8.0, 104 + 8 * self.row as i32);
                }
            }
            Page::Host => self.draw_host(&mut pen, ctx),
            Page::Hosting => draw_hosting(&mut pen, ctx, self.row),
            Page::Setup => self.draw_setup(&mut pen, ctx),
            Page::Options => draw_options(&mut pen, ctx.settings, self.row),
            Page::Data => {
                pen.title("p_option");
                let (mut y, mut row) = (32, 0);
                for (text, item) in data_lines(ctx) {
                    if item.is_none() {
                        y += 8;
                        pen.text(&text, 24.0, y, Font::White);
                    } else {
                        pen.text(&text, 48.0, y, Font::Bronze);
                        if row == self.row {
                            pen.cursor(32.0, y);
                        }
                        row += 1;
                    }
                    y += 12;
                }
            }
            Page::Updates => draw_updates(&mut pen, ctx, self.row),
            Page::Restart => pen.message(
                "Start the new version now?\n\nWhat you have not saved is lost.\n\n\
                 Press Y or Enter to restart.",
            ),
            Page::RemoveData => pen.message(
                "Remove Quake from this app?\n\nSaved games and settings stay,\n\
                 and so do your original files.\nThe app closes and asks for\n\
                 Quake the next time.\n\nPress Y or Enter to remove it.",
            ),
            Page::RemoveExpansion(expansion) => pen.message(&format!(
                "Remove {}\nfrom this app?\n\nSaved games and your original\n\
                 files stay.\n\nPress Y or Enter to remove it.",
                expansion.title
            )),
            Page::ResetSettings => pen.message(
                "Reset options and controls?\n\nYour name, friends and saved\n\
                 games stay.\n\nPress Y or Enter to reset them.",
            ),
            Page::Keys => self.draw_keys(&mut pen, ctx.settings),
            Page::Help => pen.picture(&format!("help{}", self.help_page), 0.0, 0.0),
            Page::Quit => pen.message("Do you really want to quit?\n\nPress Y or Enter to quit."),
        }
    }

    fn draw_host(&self, pen: &mut Pen, ctx: &Context) {
        let choice = self.host_choice(ctx);
        let limit = |n: u32, unit: &str| match n {
            0 => "none".into(),
            n => format!("{n} {unit}"),
        };
        let mode = match choice.mode {
            Mode::Deathmatch => "deathmatch",
            _ => "cooperative",
        };
        let row = |row: HostRow| match row {
            HostRow::Campaign => ("Campaign", title(choice.campaign).into()),
            HostRow::Mode => ("Game", mode.into()),
            HostRow::Map => ("Map", choice.map.clone()),
            HostRow::Players => ("Players", choice.max_players.to_string()),
            HostRow::Frags => ("Frag limit", limit(choice.frag_limit, "frags")),
            HostRow::Time => ("Time limit", limit(choice.time_limit, "minutes")),
            HostRow::Reach => (
                "Open to",
                match choice.is_on_internet {
                    true => "friends anywhere",
                    false => "local network",
                }
                .into(),
            ),
            HostRow::Begin => ("Begin game", String::new()),
        };
        let rows: Vec<_> = host_rows(ctx).iter().map(|&r| row(r)).collect();
        pen.title("p_multi");
        pen.rows(&rows, self.row);
    }

    fn draw_setup(&self, pen: &mut Pen, ctx: &Context) {
        pen.title("p_multi");
        let rows = [
            ("Your name", String::new()),
            ("Shirt", String::new()),
            ("Pants", String::new()),
            ("Done", String::new()),
        ];
        pen.rows(&rows, self.row);
        pen.field(&self.player.name, 176.0, 40, MAX_NAME, self.row == 0);
        for (i, row) in [self.player.shirt, self.player.pants]
            .into_iter()
            .enumerate()
        {
            let y = 56.0 + i as f32 * 16.0;
            pen.fill([176.0, y, 48.0, 8.0], cloth_color(&ctx.campaigns.main, row));
        }
    }

    fn draw_keys(&self, pen: &mut Pen, settings: &Settings) {
        pen.title("ttl_cstm");
        let hint = if self.is_binding {
            "Press a button for this action"
        } else {
            "Enter to change, Backspace to clear"
        };
        pen.text(hint, 16.0, 32, Font::White);
        // The list scrolls when it is longer than the screen.
        let first = (self.row + 1).saturating_sub(LIST_ROWS);
        let visible = ACTIONS.iter().enumerate().skip(first).take(LIST_ROWS);
        for (i, (action, _, label, _)) in visible {
            let y = 48 + 8 * (i - first) as i32;
            pen.text(label, 24.0, y, Font::Bronze);
            let buttons: Vec<String> = settings.buttons(*action).map(Button::label).collect();
            let text = match buttons.as_slice() {
                [] => "???".into(),
                buttons => buttons.join(" or "),
            };
            pen.text(&text, 160.0, y, Font::White);
            if i == self.row {
                pen.cursor(8.0, y);
            }
        }
    }
}

/// The rows of a game to host. The first ones choose a value from a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostRow {
    Campaign,
    Mode,
    Map,
    Players,
    Frags,
    Time,
    Reach,
    Begin,
}

const HOST_ROWS: [HostRow; 8] = [
    HostRow::Campaign,
    HostRow::Mode,
    HostRow::Map,
    HostRow::Players,
    HostRow::Frags,
    HostRow::Time,
    HostRow::Reach,
    HostRow::Begin,
];

/// Without expansions, there is no campaign to choose.
fn host_rows(ctx: &Context) -> &'static [HostRow] {
    match ctx.campaigns.expansions.is_empty() {
        true => &HOST_ROWS[1..],
        false => &HOST_ROWS,
    }
}

fn campaigns(ctx: &Context) -> Vec<&'static str> {
    let expansions = ctx.campaigns.expansions.iter();
    std::iter::once(MAIN)
        .chain(expansions.map(|installed| installed.expansion.id))
        .collect()
}

enum DataItem {
    Choose(Wanted),
    Open(Page),
}

/// What is installed, each with what can be done about it.
fn data_lines(ctx: &Context) -> Vec<(String, Option<DataItem>)> {
    let campaigns = ctx.campaigns;
    let edition = campaigns.main.edition;
    let mut lines = vec![
        (
            format!("Quake, {edition}: {}", describe_size(campaigns.main_size)),
            None,
        ),
        (
            "Choose another Quake".into(),
            Some(DataItem::Choose(Wanted::Quake)),
        ),
        (
            "Remove from this app".into(),
            Some(DataItem::Open(Page::RemoveData)),
        ),
    ];
    for installed in &campaigns.expansions {
        let expansion = installed.expansion;
        let size = describe_size(installed.size);
        let remove = DataItem::Open(Page::RemoveExpansion(expansion));
        lines.push((format!("{}: {size}", expansion.title), None));
        lines.push(("Remove from this app".into(), Some(remove)));
    }
    if campaigns.main.is_rerelease {
        lines.push(("Expansions".into(), None));
        let add = DataItem::Choose(Wanted::Expansion);
        lines.push(("Add an expansion".into(), Some(add)));
    }
    lines.push(("Settings".into(), None));
    let reset = DataItem::Open(Page::ResetSettings);
    lines.push(("Reset options and controls".into(), Some(reset)));
    lines
}

/// Labels, values and what happens. Nothing leads to the next game.
fn hosting_rows(ctx: &Context) -> Vec<(&'static str, String, Option<Request>)> {
    let mut rows = Vec::new();
    let Some(hosting) = &ctx.hosting else {
        return vec![("Another game", String::new(), None)];
    };
    if hosting.is_online.is_some() {
        rows.push(("Invitation", "copy".into(), Some(Request::Invite)));
        let renew = Some(Request::RenewInvitation);
        rows.push(("", "replace by a new one".into(), renew));
    }
    for (number, name) in &hosting.guests {
        let request = Some(Request::RemoveGuest(*number));
        rows.push(("Remove", name.clone(), request));
    }
    rows.push(("Another game", String::new(), None));
    rows
}

fn draw_hosting(pen: &mut Pen, ctx: &Context, row: usize) {
    pen.title("p_multi");
    let state = match ctx.hosting.as_ref().and_then(|h| h.is_online) {
        Some(true) => "Friends can join over the internet",
        Some(false) => "Looking for a way to the internet",
        None => "Open to the local network",
    };
    pen.text(state, 24.0, 28, Font::White);
    let rows = hosting_rows(ctx);
    // With many guests, the list scrolls.
    let row = row.min(rows.len() - 1);
    let first = (row + 1).saturating_sub(HOSTING_ROWS);
    let visible = rows.into_iter().skip(first).take(HOSTING_ROWS);
    let visible: Vec<_> = visible.map(|(label, value, _)| (label, value)).collect();
    pen.rows(&visible, row - first);
}

fn draw_updates(pen: &mut Pen, ctx: &Context, row: usize) {
    let (state, action) = match ctx.update {
        None => ("Only the installed app can be updated.".into(), ""),
        Some(State::Unknown) => (String::new(), "check now"),
        Some(State::Checking) => ("Looking for a new version".into(), ""),
        Some(State::UpToDate) => ("This is the newest version.".into(), "check again"),
        Some(State::Available(version)) => (format!("Version {version} is available."), "install"),
        Some(State::Installing(version)) => (format!("Installing version {version}"), ""),
        Some(State::Installed(version)) => (format!("Version {version} is installed."), "restart"),
        Some(State::Failed(reason)) => (reason.clone(), "try again"),
    };
    pen.title("p_option");
    let switch = |on: bool| if on { "on" } else { "off" }.to_string();
    let version = Version::current().to_string();
    let rows = [
        ("Update", action.to_string()),
        ("Check at start", switch(ctx.settings.check_updates)),
        ("Beta versions", switch(ctx.settings.betas)),
    ];
    pen.rows(&rows, row);
    pen.text(
        &format!("You have version {version}."),
        24.0,
        104,
        Font::Bronze,
    );
    for (i, line) in wrap(&state, 34).lines().take(5).enumerate() {
        pen.text(line, 24.0, 120 + 10 * i as i32, Font::White);
    }
}

fn draw_options(pen: &mut Pen, s: &Settings, row: usize) {
    let switch = |on: bool| if on { "on" } else { "off" }.to_string();
    let rows = [
        ("Customize controls", String::new()),
        ("Mouse speed", format!("{:.1}", s.sensitivity)),
        ("Invert mouse", switch(s.invert_mouse)),
        ("Always run", switch(s.always_run)),
        ("Sound volume", format!("{:.0}%", s.volume * 100.0)),
        ("Music volume", format!("{:.0}%", s.music * 100.0)),
        ("Brightness", format!("{:.0}%", s.brightness * 100.0)),
        ("Field of view", format!("{:.0}", s.fov)),
        ("Modern light", switch(s.modern_light)),
        ("Show speed", switch(s.show_speed)),
        ("Crosshair", switch(s.show_crosshair)),
        ("Fullscreen", switch(s.fullscreen)),
        ("Updates", String::new()),
        ("Game data, reset", String::new()),
    ];
    pen.title("p_option");
    pen.rows(&rows, row);
}

/// Draws relative to the corner of the original screen.
struct Pen<'c, 'p> {
    canvas: &'c mut Canvas<'p>,
    left: f32,
    top: f32,
    time: f64,
}

impl Pen<'_, '_> {
    fn picture(&mut self, name: &str, x: f32, y: f32) {
        self.canvas.picture(name, self.left + x, self.top + y);
    }

    fn fill(&mut self, [x, y, width, height]: [f32; 4], color: [f32; 4]) {
        let target = [self.left + x, self.top + y, width, height];
        self.canvas.fill(target, color);
    }

    fn text(&mut self, text: &str, x: f32, y: i32, font: Font) {
        self.canvas
            .text(text, self.left + x, self.top + y as f32, font);
    }

    fn title(&mut self, name: &str) {
        self.picture("qplaque", -24.0, 4.0);
        self.canvas.picture_centered(name, self.top + 4.0);
    }

    /// A page whose items are one large picture.
    fn large(&mut self, title: &str, items: &str, row: usize) {
        self.picture("qplaque", 16.0, 4.0);
        self.canvas.picture_centered(title, self.top + 4.0);
        self.picture(items, 72.0, 32.0);
        let dot = (self.time * 10.0) as usize % 6 + 1;
        let y = 32.0 + row as f32 * LARGE_ROW;
        self.picture(&format!("menudot{dot}"), 54.0, y);
    }

    /// Labels on the left, values on the right.
    fn rows(&mut self, rows: &[(&str, String)], selected: usize) {
        // Long lists move together to fit on the screen.
        let step = (152 / rows.len() as i32).min(16);
        for (i, (label, value)) in rows.iter().enumerate() {
            let y = 40 + step * i as i32;
            self.text(label, 152.0 - label.len() as f32 * CHAR, y, Font::Bronze);
            self.text(value, 176.0, y, Font::White);
        }
        self.cursor(160.0, 40 + step * selected as i32);
    }

    fn cursor(&mut self, x: f32, y: i32) {
        const ARROW: u8 = 13;
        if (self.time * 4.0) as u64 % 4 != 3 {
            self.canvas.glyph(ARROW, self.left + x, self.top + y as f32);
        }
    }

    /// A text field. Shows the end of a text that is too long.
    fn field(&mut self, text: &str, x: f32, y: i32, chars: usize, is_active: bool) {
        const CARET: u8 = 11;
        let width = (chars + 1) as f32 * CHAR + 4.0;
        self.fill([x - 2.0, y as f32 - 2.0, width, 12.0], [0.0, 0.0, 0.0, 0.6]);
        let skipped = text.chars().count().saturating_sub(chars);
        let shown: String = text.chars().skip(skipped).collect();
        self.text(&shown, x, y, Font::White);
        if is_active && ((self.time * 4.0) as u64).is_multiple_of(2) {
            let end = self.left + x + shown.len() as f32 * CHAR;
            self.canvas.glyph(CARET, end, self.top + y as f32);
        }
    }

    fn message(&mut self, text: &str) {
        let lines = text.lines().count() as f32;
        let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(0);
        let (width, height) = ((longest + 4) as f32 * CHAR, (lines + 4.0) * CHAR);
        let x = self.canvas.centered(width) - self.left;
        let y = ((HEIGHT - height) / 2.0).floor();
        self.fill([x, y, width, height], [0.0, 0.0, 0.0, 0.8]);
        let top = self.top + y + 2.0 * CHAR;
        self.canvas.text_centered(text, top, Font::White);
    }
}
