//! FreeDKII's native window front end.
//!
//! The dungeon is drawn isometrically at 30x16 pixels per tile, with raised
//! rock, gold and gem seams, room floors, creatures, heroes and the heart.
//! A DK2-style control panel on the right carries resources, mode buttons and
//! a room/creature/spell palette; the bar along the bottom carries the log.
//!
//! Window creation uses `winit`, presentation uses `softbuffer`, and text uses
//! the 8x8 bitmap font in `font8x8`. Everything above that — the isometric
//! projection, all art, the panel layout and the game loop — is ordinary safe
//! Rust in this crate.

#![forbid(unsafe_code)]

use std::fs;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use font8x8::{UnicodeFonts, BASIC_FONTS};
use freedkii_audio::Cue;
use freedkii_core::{
    Creature, CreatureKind, Difficulty, Door, DoorKind, GameEvent, Hero, HeroKind, Outcome,
    Prisoner, RoomKind, Spell, Tile, Trap, TrapKind, World, MAP_HEIGHT, MAP_WIDTH,
};
use freedkii_render::{creature_colour, room_colour, tile_colour, Framebuffer};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

/// Width of the whole logical frame.
pub const LOGICAL_W: i32 = 1280;
/// Height of the whole logical frame.
pub const LOGICAL_H: i32 = 720;
/// Width of the isometric viewport.
pub const VIEW_W: i32 = 960;
/// Height of the isometric viewport.
pub const VIEW_H: i32 = 648;
/// Left edge of the control panel.
pub const SIDEBAR_X: i32 = VIEW_W;
/// Height of the message bar.
pub const BOTTOM_H: i32 = LOGICAL_H - VIEW_H;

const HALF_W: i32 = 15;
const HALF_H: i32 = 8;
const ORIGIN_X: i32 = 360;
const ORIGIN_Y: i32 = 100;
const ROCK_HEIGHT: i32 = 10;

const GOLD: [u8; 4] = [214, 178, 98, 255];
const GOLD_DARK: [u8; 4] = [122, 92, 42, 255];
const PARCHMENT: [u8; 4] = [232, 222, 198, 255];
const DIM: [u8; 4] = [154, 143, 122, 255];
const PANEL: [u8; 4] = [32, 27, 34, 255];
const PANEL_DARK: [u8; 4] = [21, 18, 24, 255];
const PANEL_LIGHT: [u8; 4] = [52, 45, 54, 255];
const RED: [u8; 4] = [198, 56, 58, 255];
const GREEN: [u8; 4] = [108, 190, 108, 255];

/// Options for one GUI session.
#[derive(Clone, Debug)]
pub struct GuiOptions {
    /// World seed.
    pub seed: u64,
    /// Campaign level, 0-based.
    pub level: u32,
    /// Difficulty.
    pub difficulty: Difficulty,
    /// Whether to play event cues.
    pub sound: bool,
    /// If set, render one frame to this PNG and exit without opening a window.
    pub screenshot: Option<PathBuf>,
}

/// Open the native window, or write the screenshot requested in `options`.
pub fn run(options: GuiOptions) -> Result<(), String> {
    if let Some(path) = options.screenshot.clone() {
        let game = Game::new(&options);
        let canvas = game.draw();
        let frame = Framebuffer {
            width: canvas.width as usize,
            height: canvas.height as usize,
            pixels: canvas.pixels,
        };
        fs::write(&path, freedkii_render::png_bytes(&frame))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        println!(
            "Wrote {} ({}x{} pixels, level {})",
            path.display(),
            frame.width,
            frame.height,
            game.world.level + 1
        );
        return Ok(());
    }

    let event_loop = EventLoop::new().map_err(|e| format!("cannot open a window: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App::new(options);
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("window loop failed: {e}"))?;
    match app.fatal {
        Some(message) => Err(message),
        None => Ok(()),
    }
}

// ---------------------------------------------------------------------------
// Canvas
// ---------------------------------------------------------------------------

/// A clipped RGBA drawing surface.
#[derive(Clone, Debug)]
pub struct Canvas {
    /// Width in pixels.
    pub width: i32,
    /// Height in pixels.
    pub height: i32,
    /// Row-major pixels.
    pub pixels: Vec<[u8; 4]>,
}

impl Canvas {
    fn new(width: i32, height: i32) -> Canvas {
        Canvas {
            width,
            height,
            pixels: vec![[0, 0, 0, 255]; (width * height) as usize],
        }
    }

    fn put(&mut self, x: i32, y: i32, colour: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        self.pixels[(y * self.width + x) as usize] = colour;
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, colour: [u8; 4]) {
        for py in y..y + h {
            for px in x..x + w {
                self.put(px, py, colour);
            }
        }
    }

    fn frame_rect(&mut self, x: i32, y: i32, w: i32, h: i32, thickness: i32, colour: [u8; 4]) {
        self.rect(x, y, w, thickness, colour);
        self.rect(x, y + h - thickness, w, thickness, colour);
        self.rect(x, y, thickness, h, colour);
        self.rect(x + w - thickness, y, thickness, h, colour);
    }

    fn hline(&mut self, x0: i32, x1: i32, y: i32, colour: [u8; 4]) {
        for x in x0..=x1 {
            self.put(x, y, colour);
        }
    }

    fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, colour: [u8; 4]) {
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        let (mut x, mut y) = (x0, y0);
        loop {
            self.put(x, y, colour);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    fn diamond(&mut self, cx: i32, cy: i32, half_w: i32, half_h: i32, colour: [u8; 4]) {
        if half_h <= 0 {
            return;
        }
        for dy in -half_h..=half_h {
            let span = half_w - (dy.abs() * half_w) / half_h;
            self.hline(cx - span, cx + span, cy + dy, colour);
        }
    }

    fn outline_diamond(&mut self, cx: i32, cy: i32, half_w: i32, half_h: i32, colour: [u8; 4]) {
        self.line(cx - half_w, cy, cx, cy - half_h, colour);
        self.line(cx, cy - half_h, cx + half_w, cy, colour);
        self.line(cx + half_w, cy, cx, cy + half_h, colour);
        self.line(cx, cy + half_h, cx - half_w, cy, colour);
    }

    fn circle(&mut self, cx: i32, cy: i32, radius: i32, colour: [u8; 4]) {
        self.ellipse(cx, cy, radius, radius, colour);
    }

    fn ellipse(&mut self, cx: i32, cy: i32, rx: i32, ry: i32, colour: [u8; 4]) {
        if rx <= 0 || ry <= 0 {
            return;
        }
        for dy in -ry..=ry {
            let span = rx - (dy.abs() * rx) / ry;
            self.hline(cx - span, cx + span, cy + dy, colour);
        }
    }

    fn poly(&mut self, points: &[(i32, i32); 4], colour: [u8; 4]) {
        let mut low = i32::MAX;
        let mut high = i32::MIN;
        for (_, y) in points {
            low = low.min(*y);
            high = high.max(*y);
        }
        for y in low..=high {
            let mut min_x = i32::MAX;
            let mut max_x = i32::MIN;
            for edge in 0..4 {
                let (x1, y1) = points[edge];
                let (x2, y2) = points[(edge + 1) % 4];
                if (y1 <= y && y2 > y) || (y2 <= y && y1 > y) {
                    let x = x1 as i64 + (y - y1) as i64 * (x2 - x1) as i64 / (y2 - y1) as i64;
                    min_x = min_x.min(x as i32);
                    max_x = max_x.max(x as i32);
                }
            }
            if min_x <= max_x {
                self.hline(min_x, max_x, y, colour);
            }
        }
    }

    fn blit(&mut self, source: &Canvas, at_x: i32, at_y: i32) {
        for y in 0..source.height {
            for x in 0..source.width {
                let pixel = source.pixels[(y * source.width + x) as usize];
                self.put(at_x + x, at_y + y, pixel);
            }
        }
    }

    /// Draw 8x8 text at a whole-pixel scale.
    fn text(&mut self, x: i32, y: i32, text: &str, scale: i32, colour: [u8; 4]) {
        let scale = scale.max(1);
        let mut cx = x;
        for ch in text.chars() {
            if let Some(glyph) = BASIC_FONTS
                .get(ch)
                .or_else(|| BASIC_FONTS.get(ch.to_ascii_uppercase()))
            {
                for (row, bits) in glyph.iter().enumerate() {
                    for col in 0..8 {
                        if bits & (1 << col) != 0 {
                            self.rect(
                                cx + col * scale,
                                y + row as i32 * scale,
                                scale,
                                scale,
                                colour,
                            );
                        }
                    }
                }
            }
            cx += 8 * scale;
        }
    }

    fn text_centred(&mut self, cx: i32, y: i32, text: &str, scale: i32, colour: [u8; 4]) {
        let width = text.chars().count() as i32 * 8 * scale;
        self.text(cx - width / 2, y, text, scale, colour);
    }
}

/// Shorten text to `max` characters, ending with two dots when cut.
fn fit(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(2)).collect();
    out.push_str("..");
    out
}

fn shade(colour: [u8; 4], delta: i32) -> [u8; 4] {
    let clamp = |value: i32| value.clamp(0, 255) as u8;
    [
        clamp(colour[0] as i32 + delta),
        clamp(colour[1] as i32 + delta),
        clamp(colour[2] as i32 + delta),
        colour[3],
    ]
}

fn hash(x: i32, y: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h.wrapping_mul(0xC2B2_AE35) ^ (h >> 16)
}

// ---------------------------------------------------------------------------
// Isometric projection
// ---------------------------------------------------------------------------

/// Screen centre of a map tile's top diamond.
pub fn tile_centre(x: i32, y: i32) -> (i32, i32) {
    (ORIGIN_X + (x - y) * HALF_W, ORIGIN_Y + (x + y) * HALF_H)
}

/// Inverse projection, ignoring raised rock. Returns a map coordinate even if
/// it lies just outside the map; callers clamp.
pub fn screen_to_tile(px: i32, py: i32) -> (i32, i32) {
    let dx = (px - ORIGIN_X) as f64;
    let dy = (py - ORIGIN_Y) as f64;
    let x = (dx / HALF_W as f64 + dy / HALF_H as f64) / 2.0;
    let y = (dy / HALF_H as f64 - dx / HALF_W as f64) / 2.0;
    (x.round() as i32, y.round() as i32)
}

fn inside_diamond(px: i32, py: i32, cx: i32, cy: i32) -> bool {
    (px - cx).abs() * HALF_H + (py - cy).abs() * HALF_W <= HALF_W * HALF_H
}

fn tile_height(tile: Tile) -> i32 {
    match tile {
        Tile::Rock | Tile::Gold | Tile::Gems => ROCK_HEIGHT,
        _ => 2,
    }
}

fn in_map(x: i32, y: i32) -> bool {
    x >= 0 && y >= 0 && x < MAP_WIDTH && y < MAP_HEIGHT
}

// ---------------------------------------------------------------------------
// Input state
// ---------------------------------------------------------------------------

/// Which mouse button was pressed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Click {
    /// Act with the current mode.
    Left,
    /// Sell whatever is under the cursor.
    Right,
}

/// The current interaction mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Send imps to dig or mine.
    Dig,
    /// Build the selected room.
    Build,
    /// Summon the selected creature.
    Summon,
    /// Cast the selected spell.
    Cast,
    /// Sell the tile under the cursor.
    Sell,
}

impl Mode {
    const ALL: [Mode; 5] = [Mode::Dig, Mode::Build, Mode::Summon, Mode::Cast, Mode::Sell];

    fn name(self) -> &'static str {
        match self {
            Mode::Dig => "DIG",
            Mode::Build => "BUILD",
            Mode::Summon => "SUMMON",
            Mode::Cast => "CAST",
            Mode::Sell => "SELL",
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

fn mode_rect(index: usize) -> Rect {
    Rect::new(972 + index as i32 * 59, 204, 55, 24)
}

fn palette_rect(index: usize) -> Rect {
    let column = (index % 2) as i32;
    let row = (index / 2) as i32;
    Rect::new(972 + column * 148, 282 + row * 27, 144, 25)
}

fn pause_rect() -> Rect {
    Rect::new(972, 484, 88, 26)
}

fn speed_rect() -> Rect {
    Rect::new(1066, 484, 88, 26)
}

fn restart_rect() -> Rect {
    Rect::new(1160, 484, 104, 26)
}

fn next_button() -> Rect {
    Rect::new(240, 404, 210, 44)
}

fn restart_button(outcome: Outcome) -> Rect {
    match outcome {
        Outcome::Victory => Rect::new(530, 404, 210, 44),
        Outcome::Defeat => Rect::new(350, 404, 260, 44),
    }
}

// ---------------------------------------------------------------------------
// Game state
// ---------------------------------------------------------------------------

/// One GUI session: world, interaction state and frame timing.
pub struct Game {
    /// The simulation.
    pub world: World,
    /// Current interaction mode.
    pub mode: Mode,
    room_index: usize,
    creature_index: usize,
    spell_index: usize,
    paused: bool,
    speed_index: usize,
    sound: bool,
    hover: Option<(i32, i32)>,
    drag: Option<(i32, i32)>,
    accumulator: f64,
    toast: Option<(String, Instant)>,
    last_cue: Option<Instant>,
}

impl Game {
    /// Start a level.
    pub fn new(options: &GuiOptions) -> Game {
        Game {
            world: World::start_with(options.seed, options.level, options.difficulty),
            mode: Mode::Dig,
            room_index: 0,
            creature_index: 0,
            spell_index: 0,
            paused: false,
            speed_index: 0,
            sound: options.sound,
            hover: None,
            drag: None,
            accumulator: 0.0,
            toast: None,
            last_cue: None,
        }
    }

    fn speed_multiplier(&self) -> f64 {
        [1.0, 2.0, 4.0][self.speed_index.min(2)]
    }

    fn speed_label(&self) -> &'static str {
        ["1X", "2X", "4X"][self.speed_index.min(2)]
    }

    /// Advance the simulation by `dt` seconds.
    pub fn update(&mut self, dt: f64) {
        if self.paused || self.world.outcome.is_some() {
            self.collect_sound();
            return;
        }
        // Twelve ticks a second is close to the original's pace and keeps a
        // ten-wave level to a few minutes.
        self.accumulator += dt.clamp(0.0, 0.1) * 12.0 * self.speed_multiplier();
        let mut steps = 0;
        while self.accumulator >= 1.0 && steps < 12 {
            self.world.step();
            self.accumulator -= 1.0;
            steps += 1;
        }
        self.collect_sound();
    }

    fn collect_sound(&mut self) {
        let events = std::mem::take(&mut self.world.events);
        if !self.sound || events.is_empty() {
            return;
        }
        let now = Instant::now();
        if let Some(last) = self.last_cue {
            if now.duration_since(last) < Duration::from_millis(140) {
                return;
            }
        }
        let cue = events.iter().find_map(|event| match event {
            GameEvent::Dig => Some(Cue::Dig),
            GameEvent::Mined => Some(Cue::Mined),
            GameEvent::Build => Some(Cue::Build),
            GameEvent::Summon => Some(Cue::Summon),
            GameEvent::Cast => Some(Cue::Cast),
            GameEvent::HeroFell => Some(Cue::HeroFell),
            GameEvent::Trap => Some(Cue::Trap),
            GameEvent::Victory => Some(Cue::Victory),
            GameEvent::Defeat => Some(Cue::Defeat),
        });
        if let Some(cue) = cue {
            if freedkii_audio::play(cue) {
                self.last_cue = Some(now);
            }
        }
    }

    /// Pick the visible tile under a viewport point, accounting for raised rock.
    pub fn pick_tile(&self, px: i32, py: i32) -> Option<(i32, i32)> {
        for probe_y in [py - 6, py - 10, py, py - 14] {
            let (rx, ry) = screen_to_tile(px, probe_y);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (x, y) = (rx + dx, ry + dy);
                    if !in_map(x, y) {
                        continue;
                    }
                    let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
                    let (cx, cy) = tile_centre(x, y);
                    let top = cy - tile_height(tile);
                    if inside_diamond(px, py, cx, top) {
                        return Some((x, y));
                    }
                }
            }
        }
        let (x, y) = screen_to_tile(px, py - 6);
        if in_map(x, y) {
            Some((x, y))
        } else {
            None
        }
    }

    /// Set the hovered tile from a viewport point.
    pub fn hover_at(&mut self, px: i32, py: i32) {
        self.hover = if px >= 0 && py >= 0 && px < VIEW_W && py < VIEW_H {
            self.pick_tile(px, py)
        } else {
            None
        };
    }

    /// Handle a mouse press in logical frame coordinates.
    pub fn press(&mut self, x: i32, y: i32, button: Click) {
        if let Some(outcome) = self.world.outcome {
            if button == Click::Right {
                return;
            }
            if outcome == Outcome::Victory
                && !self.world.campaign_complete
                && next_button().contains(x, y)
            {
                self.next_level();
            } else if restart_button(outcome).contains(x, y) {
                self.restart();
            }
            return;
        }

        if x >= SIDEBAR_X {
            for (index, mode) in Mode::ALL.iter().enumerate() {
                if mode_rect(index).contains(x, y) {
                    self.mode = *mode;
                    return;
                }
            }
            if pause_rect().contains(x, y) {
                self.paused = !self.paused;
                return;
            }
            if speed_rect().contains(x, y) {
                self.speed_index = (self.speed_index + 1) % 3;
                return;
            }
            if restart_rect().contains(x, y) {
                self.restart();
                return;
            }
            if self.palette_len() > 0 {
                for index in 0..self.palette_len() {
                    if palette_rect(index).contains(x, y) {
                        match self.mode {
                            Mode::Build => self.room_index = index,
                            Mode::Summon => self.creature_index = index,
                            Mode::Cast => self.spell_index = index,
                            _ => {}
                        }
                        return;
                    }
                }
            }
            return;
        }

        if y >= VIEW_H {
            return;
        }
        let Some((tx, ty)) = self.pick_tile(x, y) else {
            return;
        };
        if button == Click::Right {
            self.drag = None;
            self.sell(tx, ty);
        } else if self.mode == Mode::Build {
            // Rooms are dragged out, like the original build tool.
            self.drag = Some((tx, ty));
        } else {
            self.act(tx, ty);
        }
    }

    /// Finish a drag on mouse release.
    pub fn release(&mut self, x: i32, y: i32) {
        let Some((sx, sy)) = self.drag.take() else {
            return;
        };
        let (ex, ey) = if x >= 0 && y >= 0 && x < VIEW_W && y < VIEW_H {
            self.pick_tile(x, y).unwrap_or((sx, sy))
        } else {
            (sx, sy)
        };
        let left = sx.min(ex);
        let top = sy.min(ey);
        let width = (sx - ex).abs() + 1;
        let height = (sy - ey).abs() + 1;
        let room = RoomKind::ALL[self.room_index.min(RoomKind::ALL.len() - 1)];
        match self.world.build(left, top, width, height, room) {
            Ok(()) => self.toast = None,
            Err(message) => self.toast = Some((message, Instant::now())),
        }
        self.collect_sound();
    }

    fn act(&mut self, x: i32, y: i32) {
        let result = match self.mode {
            Mode::Dig => self.world.dig(x, y),
            Mode::Build => self.world.build(
                x,
                y,
                1,
                1,
                RoomKind::ALL[self.room_index.min(RoomKind::ALL.len() - 1)],
            ),
            Mode::Sell => self.world.sell(x, y),
            Mode::Summon => self
                .world
                .summon(CreatureKind::ALL[self.creature_index.min(CreatureKind::ALL.len() - 1)]),
            Mode::Cast => self
                .world
                .cast(Spell::ALL[self.spell_index.min(Spell::ALL.len() - 1)]),
        };
        match result {
            Ok(()) => self.toast = None,
            Err(message) => self.toast = Some((message, Instant::now())),
        }
        self.collect_sound();
    }

    fn sell(&mut self, x: i32, y: i32) {
        match self.world.sell(x, y) {
            Ok(()) => self.toast = None,
            Err(message) => self.toast = Some((message, Instant::now())),
        }
        self.collect_sound();
    }

    fn palette_len(&self) -> usize {
        match self.mode {
            Mode::Build => RoomKind::ALL.len(),
            Mode::Summon => CreatureKind::ALL.len(),
            Mode::Cast => Spell::ALL.len(),
            Mode::Dig | Mode::Sell => 0,
        }
    }

    /// Cycle the current palette selection.
    pub fn cycle_selection(&mut self, direction: i32) {
        let len = self.palette_len();
        if len == 0 {
            return;
        }
        let offset = if direction >= 0 { 1 } else { len - 1 };
        match self.mode {
            Mode::Build => self.room_index = (self.room_index + offset) % len,
            Mode::Summon => self.creature_index = (self.creature_index + offset) % len,
            Mode::Cast => self.spell_index = (self.spell_index + offset) % len,
            _ => {}
        }
    }

    /// Toggle pause.
    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    /// Cycle simulation speed.
    pub fn cycle_speed(&mut self) {
        self.speed_index = (self.speed_index + 1) % 3;
    }

    /// Toggle event sound.
    pub fn toggle_sound(&mut self) {
        self.sound = !self.sound;
    }

    /// Restart the current level.
    pub fn restart(&mut self) {
        let (seed, level, difficulty) = (self.world.seed, self.world.level, self.world.difficulty);
        self.world = World::start_with(seed, level, difficulty);
        self.accumulator = 0.0;
        self.paused = false;
        self.drag = None;
        self.toast = None;
    }

    /// Write a quicksave beside the working directory.
    pub fn quicksave(&mut self) {
        match fs::write("freedkii-quicksave.txt", self.world.save_text()) {
            Ok(()) => self.toast = Some(("Quicksaved.".to_string(), Instant::now())),
            Err(error) => self.toast = Some((format!("Could not save: {error}"), Instant::now())),
        }
    }

    /// Read the quicksave, if one exists.
    pub fn quickload(&mut self) {
        let result = fs::read_to_string("freedkii-quicksave.txt")
            .map_err(|error| format!("Could not read quicksave: {error}"))
            .and_then(|text| World::load_text(&text));
        match result {
            Ok(world) => {
                self.world = world;
                self.accumulator = 0.0;
                self.paused = false;
                self.drag = None;
                self.toast = Some(("Quicksave loaded.".to_string(), Instant::now()));
            }
            Err(message) => self.toast = Some((message, Instant::now())),
        }
    }

    /// Descend to the next level after a victory.
    pub fn next_level(&mut self) {
        match self.world.next_level() {
            Ok(next) => {
                self.world = next;
                self.accumulator = 0.0;
                self.paused = false;
                self.toast = None;
            }
            Err(message) => self.toast = Some((message, Instant::now())),
        }
    }

    /// React to a character key; returns whether it was consumed.
    pub fn key(&mut self, key: &str) -> bool {
        match key.to_ascii_lowercase().as_str() {
            "1" => self.mode = Mode::Dig,
            "2" => self.mode = Mode::Build,
            "3" => self.mode = Mode::Summon,
            "4" => self.mode = Mode::Cast,
            "5" => self.mode = Mode::Sell,
            "q" => self.cycle_selection(-1),
            "e" => self.cycle_selection(1),
            "p" => self.toggle_pause(),
            "f" => self.cycle_speed(),
            "m" => self.toggle_sound(),
            "r" => self.restart(),
            "n" => {
                if self.world.outcome == Some(Outcome::Victory) {
                    self.next_level();
                }
            }
            "g" => self.quicksave(),
            "l" => self.quickload(),
            _ => return false,
        }
        true
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    fn draw(&self) -> Canvas {
        let mut view = Canvas::new(VIEW_W, VIEW_H);
        self.draw_world(&mut view);

        let mut canvas = Canvas::new(LOGICAL_W, LOGICAL_H);
        canvas.rect(0, 0, LOGICAL_W, LOGICAL_H, PANEL_DARK);
        canvas.blit(&view, 0, 0);
        self.draw_sidebar(&mut canvas);
        self.draw_bottom(&mut canvas);
        if let Some(outcome) = self.world.outcome {
            self.draw_overlay(&mut canvas, outcome);
        }
        canvas
    }

    fn draw_world(&self, canvas: &mut Canvas) {
        for diagonal in 0..(MAP_WIDTH + MAP_HEIGHT - 1) {
            let start = (diagonal - (MAP_HEIGHT - 1)).max(0);
            let end = diagonal.min(MAP_WIDTH - 1);
            for x in start..=end {
                let y = diagonal - x;
                let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
                self.draw_tile(canvas, x, y, tile);
            }
        }

        enum Actor<'a> {
            Trap(&'a Trap),
            Door(&'a Door),
            Prisoner(&'a Prisoner),
            Creature(&'a Creature),
            Hero(&'a Hero),
            Heart,
        }

        let mut actors: Vec<(i32, u8, Actor)> = Vec::new();
        for trap in &self.world.traps {
            actors.push((trap.at.0 + trap.at.1, 0, Actor::Trap(trap)));
        }
        for door in &self.world.doors {
            actors.push((door.at.0 + door.at.1, 1, Actor::Door(door)));
        }
        for prisoner in &self.world.prisoners {
            actors.push((prisoner.at.0 + prisoner.at.1, 2, Actor::Prisoner(prisoner)));
        }
        for creature in &self.world.creatures {
            actors.push((creature.at.0 + creature.at.1, 3, Actor::Creature(creature)));
        }
        for hero in &self.world.heroes {
            actors.push((hero.at.0 + hero.at.1, 4, Actor::Hero(hero)));
        }
        actors.push((
            self.world.heart_at.0 + self.world.heart_at.1,
            5,
            Actor::Heart,
        ));
        actors.sort_by_key(|(depth, order, _)| (*depth, *order));

        for (_, _, actor) in actors {
            match actor {
                Actor::Trap(trap) => draw_trap(canvas, trap),
                Actor::Door(door) => draw_door(canvas, door),
                Actor::Prisoner(prisoner) => {
                    let (cx, cy) = tile_centre(prisoner.at.0, prisoner.at.1);
                    draw_unit(canvas, cx, cy, [168, 166, 176, 255], 6, 0, 0, false);
                }
                Actor::Creature(creature) => {
                    let (cx, cy) = tile_centre(creature.at.0, creature.at.1);
                    let radius = match creature.kind {
                        CreatureKind::Horny => 12,
                        CreatureKind::BileDemon => 11,
                        CreatureKind::BlackKnight | CreatureKind::DarkAngel => 10,
                        _ => 8,
                    };
                    draw_unit(
                        canvas,
                        cx,
                        cy,
                        creature_colour(creature.kind),
                        radius,
                        creature.hp,
                        creature.max_hp(),
                        false,
                    );
                    decorate_creature(canvas, creature.kind, cx, cy + 5, radius);
                }
                Actor::Hero(hero) => {
                    let (cx, cy) = tile_centre(hero.at.0, hero.at.1);
                    let colour = if hero.enraged > 0 {
                        [246, 200, 84, 255]
                    } else if hero.kind == HeroKind::Chicken {
                        [246, 246, 232, 255]
                    } else {
                        [214, 218, 230, 255]
                    };
                    draw_unit(
                        canvas,
                        cx,
                        cy,
                        colour,
                        8,
                        hero.hp,
                        hero.kind.base_hp(),
                        true,
                    );
                }
                Actor::Heart => draw_heart(canvas, self.world.heart_at, self.world.tick),
            }
        }

        if let Some((x, y)) = self.hover {
            let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
            let (cx, cy) = tile_centre(x, y);
            let top = cy - tile_height(tile);
            let colour = if self.mode == Mode::Sell { RED } else { GOLD };
            canvas.outline_diamond(cx, top, HALF_W, HALF_H, colour);
        }

        if let Some((sx, sy)) = self.drag {
            let (ex, ey) = self.hover.unwrap_or((sx, sy));
            let left = sx.min(ex);
            let right = sx.max(ex);
            let top = sy.min(ey);
            let bottom = sy.max(ey);
            for y in top..=bottom {
                for x in left..=right {
                    let (cx, cy) = tile_centre(x, y);
                    canvas.outline_diamond(cx, cy - tile_height(Tile::Rock), HALF_W, HALF_H, GOLD);
                }
            }
            let room = RoomKind::ALL[self.room_index.min(RoomKind::ALL.len() - 1)];
            let tiles = ((right - left + 1) * (bottom - top + 1)) as u32;
            canvas.text(
                12,
                VIEW_H - 22,
                &format!(
                    "{}  {} X {}  {} GOLD",
                    room.name().to_ascii_uppercase(),
                    right - left + 1,
                    bottom - top + 1,
                    tiles * room.cost()
                ),
                1,
                GOLD,
            );
        }
    }

    fn draw_tile(&self, canvas: &mut Canvas, x: i32, y: i32, tile: Tile) {
        let (cx, cy) = tile_centre(x, y);
        let base = tile_colour(tile);
        let grain = (hash(x, y) % 15) as i32 - 7;
        let top_colour = shade(base, grain);
        let raised = tile_height(tile);

        if raised > 3 {
            let top = cy - raised;
            let left_face = [
                (cx - HALF_W, top),
                (cx, top + HALF_H),
                (cx, top + HALF_H + raised),
                (cx - HALF_W, top + raised),
            ];
            let right_face = [
                (cx, top + HALF_H),
                (cx + HALF_W, top),
                (cx + HALF_W, top + raised),
                (cx, top + HALF_H + raised),
            ];
            canvas.poly(&left_face, shade(top_colour, -34));
            canvas.poly(&right_face, shade(top_colour, -18));
        }

        let top = cy - raised;
        canvas.diamond(cx, top, HALF_W, HALF_H, top_colour);
        canvas.line(cx - HALF_W, top, cx, top - HALF_H, shade(top_colour, 24));
        canvas.line(cx, top - HALF_H, cx + HALF_W, top, shade(top_colour, 18));
        canvas.line(cx - HALF_W, top, cx, top + HALF_H, shade(top_colour, -16));
        canvas.line(cx, top + HALF_H, cx + HALF_W, top, shade(top_colour, -20));

        match tile {
            Tile::Gold | Tile::Gems => {
                let nugget = if tile == Tile::Gold {
                    [246, 208, 78, 255]
                } else {
                    [92, 232, 238, 255]
                };
                for i in 0..4 {
                    let n = hash(x * 7 + i, y * 11 - i);
                    let px = cx - 8 + (n % 17) as i32;
                    let py = top - 4 + ((n >> 8) % 9) as i32;
                    canvas.rect(px, py, 2, 2, nugget);
                }
            }
            Tile::Dirt | Tile::Floor => {
                if hash(x, y * 3) % 7 == 0 {
                    canvas.rect(cx - 5, top + 2, 4, 2, shade(top_colour, -18));
                }
            }
            Tile::HeroGate => {
                canvas.outline_diamond(cx, top, HALF_W - 2, HALF_H - 1, [150, 92, 220, 255]);
                canvas.diamond(cx, top, 4, 3, [198, 132, 255, 255]);
            }
            Tile::Heart => {
                canvas.outline_diamond(cx, top, HALF_W - 3, HALF_H - 2, [236, 116, 108, 255]);
            }
            _ => {}
        }

        if let Some(room) = tile.room() {
            canvas.outline_diamond(
                cx,
                top,
                HALF_W - 3,
                HALF_H - 2,
                shade(room_colour(room), 26),
            );
            if hash(x, y) % 3 == 0 {
                draw_room_prop(canvas, room, cx, top);
            }
        }
    }

    fn draw_sidebar(&self, canvas: &mut Canvas) {
        canvas.rect(SIDEBAR_X, 0, LOGICAL_W - SIDEBAR_X, VIEW_H, PANEL);
        canvas.rect(SIDEBAR_X, 0, 2, VIEW_H, GOLD_DARK);
        canvas.rect(SIDEBAR_X + 2, 0, 1, VIEW_H, shade(PANEL, 18));
        canvas.rect(SIDEBAR_X + 14, 52, LOGICAL_W - SIDEBAR_X - 28, 1, GOLD_DARK);

        canvas.text(SIDEBAR_X + 14, 12, "FREEDKII", 2, GOLD);
        canvas.text(
            SIDEBAR_X + 14,
            36,
            &fit(
                &format!(
                    "LEVEL {} - {}",
                    self.world.level + 1,
                    self.world.level_name().to_ascii_uppercase()
                ),
                34,
            ),
            1,
            DIM,
        );

        let stats = [
            ("GOLD", self.world.gold.to_string()),
            ("MANA", self.world.mana.to_string()),
            ("RESEARCH", self.world.research.to_string()),
            (
                "HEART",
                format!("{}/{}", self.world.heart_hp.max(0), self.world.heart_max),
            ),
            ("ARMY", self.world.creatures.len().to_string()),
            ("HEROES", self.world.heroes.len().to_string()),
            (
                "WAVE",
                format!(
                    "{}/{}",
                    self.world.waves_spawned.min(self.world.waves_total),
                    self.world.waves_total
                ),
            ),
        ];
        for (index, (label, value)) in stats.iter().enumerate() {
            let y = 62 + index as i32 * 17;
            canvas.text(SIDEBAR_X + 14, y, label, 1, DIM);
            canvas.text(SIDEBAR_X + 182, y, value, 1, PARCHMENT);
        }
        canvas.text(
            SIDEBAR_X + 14,
            184,
            &format!(
                "SCORE {}   DIFFICULTY {}",
                self.world.score,
                self.world.difficulty.token().to_ascii_uppercase()
            ),
            1,
            GOLD,
        );

        for (index, mode) in Mode::ALL.iter().enumerate() {
            let rect = mode_rect(index);
            let selected = self.mode == *mode;
            let fill = if selected { GOLD_DARK } else { PANEL_LIGHT };
            canvas.rect(rect.x, rect.y, rect.w, rect.h, fill);
            canvas.frame_rect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                1,
                if selected { GOLD } else { shade(PANEL, 8) },
            );
            canvas.text_centred(
                rect.x + rect.w / 2,
                rect.y + 8,
                mode.name(),
                1,
                if selected { PARCHMENT } else { DIM },
            );
        }

        let (selected_title, selected_detail) = match self.mode {
            Mode::Build => {
                let room = RoomKind::ALL[self.room_index.min(RoomKind::ALL.len() - 1)];
                (
                    format!(
                        "{}  {} GOLD/TILE",
                        room.name().to_ascii_uppercase(),
                        room.cost()
                    ),
                    room.effect().to_string(),
                )
            }
            Mode::Summon => {
                let kind = CreatureKind::ALL[self.creature_index.min(CreatureKind::ALL.len() - 1)];
                (
                    format!(
                        "{}  {} MANA",
                        kind.name().to_ascii_uppercase(),
                        kind.mana_cost()
                    ),
                    format!(
                        "{} HP  {} DMG  TIER {}  PAY {}",
                        kind.base_hp(),
                        kind.base_damage(),
                        kind.research_tier(),
                        kind.pay()
                    ),
                )
            }
            Mode::Cast => {
                let spell = Spell::ALL[self.spell_index.min(Spell::ALL.len() - 1)];
                (
                    format!(
                        "{}  {} MANA",
                        spell.name().to_ascii_uppercase(),
                        spell.cost()
                    ),
                    spell.effect().to_string(),
                )
            }
            Mode::Dig => (
                "SEND IMPS TO DIG".to_string(),
                "Click rock, gold or gems.".to_string(),
            ),
            Mode::Sell => (
                "SELL A TILE".to_string(),
                "Half the build cost is returned.".to_string(),
            ),
        };
        canvas.text(SIDEBAR_X + 14, 236, &fit(&selected_title, 36), 1, GOLD);
        canvas.text(
            SIDEBAR_X + 14,
            250,
            &fit(&selected_detail, 38),
            1,
            PARCHMENT,
        );

        let palette_title = match self.mode {
            Mode::Build => "ROOMS",
            Mode::Summon => "CREATURES",
            Mode::Cast => "SPELLS",
            _ => "ORDERS",
        };
        canvas.text(SIDEBAR_X + 14, 268, palette_title, 1, DIM);

        if self.palette_len() == 0 {
            let lines = match self.mode {
                Mode::Dig => vec![
                    "1  DIG      CLICK ROCK",
                    "2  BUILD    CLICK FLOOR",
                    "3  SUMMON   CLICK MAP",
                    "4  CAST     CLICK MAP",
                    "5  SELL     CLICK TILE",
                ],
                _ => vec![
                    "LEFT CLICK A TILE TO SELL",
                    "ROOMS, TRAPS AND DOORS",
                    "RETURN HALF THEIR COST",
                    "RIGHT CLICK ANY TILE",
                    "ALSO SELLS IT",
                ],
            };
            for (index, line) in lines.iter().enumerate() {
                canvas.text(SIDEBAR_X + 14, 292 + index as i32 * 18, line, 1, PARCHMENT);
            }
        } else {
            let names: Vec<String> = match self.mode {
                Mode::Build => RoomKind::ALL
                    .iter()
                    .map(|room| room.name().to_ascii_uppercase())
                    .collect(),
                Mode::Summon => CreatureKind::ALL
                    .iter()
                    .map(|kind| kind.name().to_ascii_uppercase())
                    .collect(),
                Mode::Cast => Spell::ALL
                    .iter()
                    .map(|spell| spell.name().to_ascii_uppercase())
                    .collect(),
                _ => Vec::new(),
            };
            let selected = match self.mode {
                Mode::Build => self.room_index,
                Mode::Summon => self.creature_index,
                Mode::Cast => self.spell_index,
                _ => 0,
            };
            for (index, name) in names.iter().enumerate() {
                let rect = palette_rect(index);
                let chosen = index == selected;
                canvas.rect(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    if chosen { GOLD_DARK } else { shade(PANEL, 5) },
                );
                if chosen {
                    canvas.frame_rect(rect.x, rect.y, rect.w, rect.h, 1, GOLD);
                }
                canvas.text(
                    rect.x + 5,
                    rect.y + 8,
                    &fit(name, 17),
                    1,
                    if chosen { PARCHMENT } else { DIM },
                );
            }
        }

        let control = |canvas: &mut Canvas, rect: Rect, label: &str, active: bool| {
            canvas.rect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                if active { GOLD_DARK } else { PANEL_LIGHT },
            );
            canvas.frame_rect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                1,
                if active { GOLD } else { shade(PANEL, 8) },
            );
            canvas.text_centred(rect.x + rect.w / 2, rect.y + 9, label, 1, PARCHMENT);
        };
        control(
            canvas,
            pause_rect(),
            if self.paused { "RESUME" } else { "PAUSE" },
            self.paused,
        );
        control(
            canvas,
            speed_rect(),
            self.speed_label(),
            self.speed_index > 0,
        );
        control(canvas, restart_rect(), "RESTART", false);

        let hints = [
            "CLICK THE MAP TO ACT",
            "DRAG TO BUILD A ROOM",
            "1-5 MODE   Q/E CHOOSE",
            "SPACE PAUSE   F SPEED",
            "G SAVE   L LOAD   M SOUND",
            "N NEXT   R RESTART   ESC",
        ];
        for (index, line) in hints.iter().enumerate() {
            canvas.text(SIDEBAR_X + 14, 524 + index as i32 * 14, line, 1, DIM);
        }
        if let Some((x, y)) = self.hover {
            let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
            canvas.text(
                SIDEBAR_X + 14,
                620,
                &format!(
                    "{},{}  {}",
                    x,
                    y,
                    freedkii_core::tile_name(tile).to_ascii_uppercase()
                ),
                1,
                DIM,
            );
        } else {
            canvas.text(SIDEBAR_X + 14, 620, "HOVER THE DUNGEON", 1, shade(DIM, -30));
        }
    }

    fn draw_bottom(&self, canvas: &mut Canvas) {
        canvas.rect(0, VIEW_H, LOGICAL_W, BOTTOM_H, PANEL_DARK);
        canvas.rect(0, VIEW_H, LOGICAL_W, 2, GOLD_DARK);
        let mut lines: Vec<String> = self.world.log.iter().rev().take(3).cloned().collect();
        lines.reverse();
        if let Some((message, _)) = &self.toast {
            lines.push(format!("! {message}"));
            if lines.len() > 3 {
                lines.remove(0);
            }
        }
        for (index, line) in lines.iter().enumerate() {
            canvas.text(
                14,
                VIEW_H + 8 + index as i32 * 18,
                &fit(line, 150),
                1,
                if line.starts_with('!') {
                    RED
                } else {
                    PARCHMENT
                },
            );
        }
        if self.paused {
            canvas.text(LOGICAL_W - 108, VIEW_H + 8, "PAUSED", 1, GOLD);
        }
    }

    fn draw_overlay(&self, canvas: &mut Canvas, outcome: Outcome) {
        canvas.rect(0, 0, VIEW_W, VIEW_H, [9, 7, 11, 255]);
        canvas.rect(200, 150, 560, 330, PANEL);
        canvas.frame_rect(200, 150, 560, 330, 2, GOLD_DARK);
        canvas.frame_rect(206, 156, 548, 318, 1, shade(PANEL, 12));

        let title = if self.world.campaign_complete {
            "CAMPAIGN COMPLETE"
        } else {
            match outcome {
                Outcome::Victory => "VICTORY",
                Outcome::Defeat => "DEFEAT",
            }
        };
        let colour = match outcome {
            Outcome::Victory => GOLD,
            Outcome::Defeat => RED,
        };
        canvas.text_centred(VIEW_W / 2, 182, title, 3, colour);
        canvas.text_centred(
            VIEW_W / 2,
            226,
            &format!(
                "LEVEL {} - {}",
                self.world.level + 1,
                self.world.level_name().to_ascii_uppercase()
            ),
            1,
            PARCHMENT,
        );
        canvas.text_centred(
            VIEW_W / 2,
            250,
            &fit(&self.world.score_summary(), 64),
            1,
            DIM,
        );
        let message = match outcome {
            Outcome::Victory if self.world.campaign_complete => {
                "The last heart of the underworld is yours."
            }
            Outcome::Victory => "The heroes are broken. Descend to the next level.",
            Outcome::Defeat => "Your dungeon heart is destroyed.",
        };
        canvas.text_centred(VIEW_W / 2, 276, message, 1, PARCHMENT);

        if outcome == Outcome::Victory && !self.world.campaign_complete {
            let rect = next_button();
            canvas.rect(rect.x, rect.y, rect.w, rect.h, GOLD_DARK);
            canvas.frame_rect(rect.x, rect.y, rect.w, rect.h, 2, GOLD);
            canvas.text_centred(
                rect.x + rect.w / 2,
                rect.y + 16,
                "NEXT LEVEL  N",
                1,
                PARCHMENT,
            );
        }
        let rect = restart_button(outcome);
        canvas.rect(rect.x, rect.y, rect.w, rect.h, PANEL_LIGHT);
        canvas.frame_rect(rect.x, rect.y, rect.w, rect.h, 2, shade(PANEL, 26));
        canvas.text_centred(rect.x + rect.w / 2, rect.y + 16, "RESTART  R", 1, PARCHMENT);
    }
}

// ---------------------------------------------------------------------------
// Art
// ---------------------------------------------------------------------------

fn decorate_creature(canvas: &mut Canvas, kind: CreatureKind, cx: i32, feet: i32, radius: i32) {
    let head = feet - 10 - radius;
    match kind {
        CreatureKind::Imp => {
            canvas.line(cx - 4, head + 1, cx - 6, head - 3, [236, 214, 160, 255]);
            canvas.line(cx + 4, head + 1, cx + 6, head - 3, [236, 214, 160, 255]);
        }
        CreatureKind::Goblin => {
            canvas.line(cx - 4, head, cx - 8, head - 2, [150, 180, 100, 255]);
            canvas.line(cx + 4, head, cx + 8, head - 2, [150, 180, 100, 255]);
        }
        CreatureKind::Skeleton => {
            canvas.rect(cx - 3, head, 2, 2, [24, 22, 24, 255]);
            canvas.rect(cx + 1, head, 2, 2, [24, 22, 24, 255]);
            for row in 0..3 {
                canvas.line(
                    cx - 3,
                    head + 5 + row * 2,
                    cx + 3,
                    head + 5 + row * 2,
                    [190, 188, 176, 255],
                );
            }
        }
        CreatureKind::Warlock => {
            canvas.diamond(cx, head - 5, 5, 6, [72, 48, 108, 255]);
            canvas.line(cx - 6, head, cx + 6, head, [110, 80, 150, 255]);
        }
        CreatureKind::DarkElf => {
            canvas.diamond(cx, head - 1, 6, 4, [40, 68, 84, 255]);
        }
        CreatureKind::Mistress => {
            canvas.line(cx + 5, feet - 12, cx + 11, feet - 22, [240, 150, 200, 255]);
            canvas.put(cx + 12, feet - 23, [240, 150, 200, 255]);
        }
        CreatureKind::Troll => {
            canvas.line(cx + 6, feet - 10, cx + 12, feet - 20, [110, 78, 48, 255]);
            canvas.circle(cx + 13, feet - 21, 3, [140, 104, 66, 255]);
        }
        CreatureKind::Salamander => {
            canvas.line(
                cx - radius,
                feet - 4,
                cx - radius - 8,
                feet + 2,
                [190, 80, 36, 255],
            );
            canvas.line(
                cx - radius - 8,
                feet + 2,
                cx - radius - 11,
                feet - 1,
                [210, 110, 50, 255],
            );
        }
        CreatureKind::Vampire => {
            canvas.line(
                cx - radius,
                feet - 12,
                cx - radius - 5,
                feet + 1,
                [70, 16, 26, 255],
            );
            canvas.line(
                cx + radius,
                feet - 12,
                cx + radius + 5,
                feet + 1,
                [70, 16, 26, 255],
            );
            canvas.rect(cx - 2, head, 4, 1, [250, 230, 230, 255]);
        }
        CreatureKind::BileDemon => {
            canvas.ellipse(cx, feet - 8, radius - 2, radius - 3, [160, 174, 78, 255]);
            canvas.line(cx - 5, head + 1, cx - 7, head - 3, [226, 214, 144, 255]);
            canvas.line(cx + 5, head + 1, cx + 7, head - 3, [226, 214, 144, 255]);
        }
        CreatureKind::BlackKnight => {
            canvas.rect(cx - 5, head - 2, 10, 7, [44, 44, 54, 255]);
            canvas.rect(cx - 4, head + 1, 8, 2, [180, 180, 194, 255]);
            canvas.line(cx, head - 2, cx, head - 7, [180, 180, 194, 255]);
        }
        CreatureKind::DarkAngel => {
            canvas.diamond(cx - radius - 2, feet - 14, 5, 7, [214, 220, 236, 255]);
            canvas.diamond(cx + radius + 2, feet - 14, 5, 7, [214, 220, 236, 255]);
        }
        CreatureKind::Horny => {
            canvas.line(cx - 5, head, cx - 9, head - 6, [238, 226, 196, 255]);
            canvas.line(cx + 5, head, cx + 9, head - 6, [238, 226, 196, 255]);
            canvas.line(cx - 9, head - 6, cx - 11, head - 8, [238, 226, 196, 255]);
            canvas.line(cx + 9, head - 6, cx + 11, head - 8, [238, 226, 196, 255]);
        }
    }
}

fn draw_room_prop(canvas: &mut Canvas, room: RoomKind, cx: i32, top: i32) {
    match room {
        RoomKind::Treasury => {
            for (dx, dy) in [(-4, 0), (1, -2), (4, 1)] {
                canvas.rect(cx + dx, top + dy, 3, 2, [236, 200, 82, 255]);
            }
        }
        RoomKind::Lair => {
            canvas.rect(cx - 7, top - 2, 14, 5, [78, 50, 40, 255]);
            canvas.rect(cx - 6, top - 1, 3, 3, [164, 148, 132, 255]);
        }
        RoomKind::TrainingRoom => {
            canvas.line(cx, top + 4, cx, top - 6, [162, 128, 86, 255]);
            canvas.line(cx - 5, top - 3, cx + 5, top - 3, [162, 128, 86, 255]);
        }
        RoomKind::Hatchery => {
            for (dx, dy) in [(-4, 1), (2, 2), (5, -1)] {
                canvas.circle(cx + dx, top + dy, 2, [228, 218, 192, 255]);
            }
        }
        RoomKind::Library => {
            canvas.rect(cx - 6, top - 4, 12, 8, [58, 42, 34, 255]);
            for row in 0..3 {
                canvas.rect(cx - 5, top - 3 + row * 3, 10, 1, [120, 150, 190, 255]);
            }
        }
        RoomKind::GuardRoom => {
            canvas.line(cx - 5, top + 3, cx - 5, top - 4, [170, 150, 120, 255]);
            canvas.line(cx - 7, top - 2, cx - 3, top - 4, [200, 200, 210, 255]);
            canvas.line(cx + 5, top + 3, cx + 5, top - 4, [170, 150, 120, 255]);
            canvas.line(cx + 3, top - 2, cx + 7, top - 4, [200, 200, 210, 255]);
        }
        RoomKind::Workshop => {
            canvas.rect(cx - 6, top - 1, 12, 4, [86, 82, 84, 255]);
            canvas.rect(cx - 3, top - 5, 6, 4, [110, 106, 108, 255]);
        }
        RoomKind::Casino => {
            canvas.diamond(cx, top, 6, 4, [60, 128, 78, 255]);
            canvas.rect(cx - 1, top - 1, 2, 2, [240, 238, 220, 255]);
        }
        RoomKind::Temple => {
            canvas.rect(cx - 5, top - 2, 10, 6, [206, 200, 184, 255]);
            canvas.rect(cx - 1, top - 8, 2, 6, [240, 226, 160, 255]);
            canvas.put(cx, top - 9, [250, 210, 90, 255]);
        }
        RoomKind::Prison => {
            for i in 0..4 {
                canvas.rect(cx - 6 + i * 4, top - 6, 1, 11, [140, 140, 148, 255]);
            }
            canvas.rect(cx - 7, top - 6, 14, 1, [140, 140, 148, 255]);
        }
        RoomKind::CombatPit => {
            canvas.outline_diamond(cx, top, 7, 4, [198, 92, 80, 255]);
            canvas.put(cx, top, [230, 180, 120, 255]);
        }
        RoomKind::Graveyard => {
            canvas.rect(cx - 3, top - 5, 7, 9, [142, 142, 150, 255]);
            canvas.rect(cx - 2, top - 4, 5, 2, [104, 104, 112, 255]);
            canvas.line(cx, top + 1, cx, top + 4, [104, 104, 112, 255]);
        }
        RoomKind::TortureChamber => {
            canvas.line(cx - 5, top - 4, cx + 5, top + 4, [150, 110, 150, 255]);
            canvas.line(cx + 5, top - 4, cx - 5, top + 4, [150, 110, 150, 255]);
        }
    }
}

fn draw_unit(
    canvas: &mut Canvas,
    cx: i32,
    cy: i32,
    colour: [u8; 4],
    radius: i32,
    hp: i32,
    max_hp: i32,
    hero: bool,
) {
    let feet = cy + 5;
    canvas.ellipse(cx, feet + 1, radius + 1, 3, [10, 8, 12, 255]);
    canvas.rect(cx - radius / 2, feet - 5, 3, 5, shade(colour, -46));
    canvas.rect(cx + radius / 2 - 3, feet - 5, 3, 5, shade(colour, -40));
    canvas.diamond(cx, feet - 10, radius, radius + 2, colour);
    canvas.diamond(cx, feet - 10, radius - 2, radius, shade(colour, 18));
    canvas.circle(
        cx,
        feet - 10 - radius - 1,
        (radius / 2).max(3),
        shade(colour, 28),
    );
    canvas.put(cx - 2, feet - 11 - radius, [20, 12, 14, 255]);
    canvas.put(cx + 2, feet - 11 - radius, [20, 12, 14, 255]);
    if hero {
        canvas.line(
            cx,
            feet - 14 - radius,
            cx,
            feet - 18 - radius,
            [190, 52, 52, 255],
        );
    }
    if max_hp > 0 && hp < max_hp {
        let width = radius * 2 + 2;
        let filled = ((hp.max(0) as i64 * width as i64) / max_hp.max(1) as i64) as i32;
        let bar_y = feet - 18 - radius;
        canvas.rect(cx - width / 2, bar_y, width, 3, [18, 12, 14, 255]);
        canvas.rect(
            cx - width / 2,
            bar_y,
            filled,
            3,
            if hero { RED } else { GREEN },
        );
    }
}

fn draw_heart(canvas: &mut Canvas, at: (i32, i32), tick: u64) {
    let (cx, cy) = tile_centre(at.0, at.1);
    let pulse = (tick / 6 % 4) as i32;
    let base = cy - 4;
    canvas.ellipse(cx, base + 8, 22 + pulse, 6, [28, 8, 12, 255]);
    canvas.diamond(cx, base - 12, 15 + pulse, 17, [96, 12, 18, 255]);
    canvas.diamond(cx, base - 14, 12 + pulse, 14, [198, 34, 40, 255]);
    canvas.diamond(cx, base - 16, 8 + pulse / 2, 10, [246, 92, 88, 255]);
    canvas.outline_diamond(cx, base - 14, 13 + pulse, 15, [255, 206, 190, 255]);
    canvas.rect(cx - 2, base - 26, 4, 14, [255, 136, 132, 255]);
    canvas.rect(cx - 7, base - 21, 14, 4, [255, 136, 132, 255]);
}

fn draw_trap(canvas: &mut Canvas, trap: &Trap) {
    let (cx, cy) = tile_centre(trap.at.0, trap.at.1);
    let colour = match trap.kind {
        TrapKind::Spike => [210, 210, 220, 255],
        TrapKind::Lightning => [140, 200, 255, 255],
        TrapKind::Gas => [130, 210, 110, 255],
        TrapKind::Fireburst => [250, 140, 60, 255],
        TrapKind::Boulder => [160, 142, 118, 255],
        TrapKind::Alarm => [240, 200, 90, 255],
    };
    for i in -1..=1 {
        let x = cx + i * 6;
        canvas.line(x, cy + 2, x, cy - 6, colour);
        canvas.put(x, cy - 7, colour);
    }
}

fn draw_door(canvas: &mut Canvas, door: &Door) {
    let (cx, cy) = tile_centre(door.at.0, door.at.1);
    let base = match door.kind {
        DoorKind::Wooden => [122, 84, 48, 255],
        DoorKind::Steel => [120, 128, 140, 255],
        DoorKind::Magic => [108, 84, 180, 255],
    };
    canvas.rect(cx - 12, cy - 16, 24, 20, shade(base, -26));
    for i in 0..4 {
        canvas.rect(cx - 11 + i * 6, cy - 15, 4, 18, base);
        canvas.rect(cx - 11 + i * 6, cy - 15, 1, 18, shade(base, 22));
    }
    canvas.rect(cx - 13, cy - 18, 26, 3, shade(base, 30));
    let health = ((door.hp.max(0) as i64 * 24) / 120).clamp(0, 24) as i32;
    canvas.rect(cx - 12, cy + 6, 24, 2, [20, 14, 16, 255]);
    canvas.rect(cx - 12, cy + 6, health, 2, GREEN);
}

// ---------------------------------------------------------------------------
// Window
// ---------------------------------------------------------------------------

struct App {
    game: Game,
    window: Option<Arc<Window>>,
    context: Option<softbuffer::Context<Arc<Window>>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    size: PhysicalSize<u32>,
    last_frame: Instant,
    cursor: Option<PhysicalPosition<f64>>,
    shown_level: u32,
    fatal: Option<String>,
}

impl App {
    fn new(options: GuiOptions) -> App {
        App {
            game: Game::new(&options),
            window: None,
            context: None,
            surface: None,
            size: PhysicalSize::new(LOGICAL_W as u32, LOGICAL_H as u32),
            last_frame: Instant::now(),
            cursor: None,
            shown_level: options.level,
            fatal: None,
        }
    }

    fn logical_cursor(&self) -> Option<(i32, i32)> {
        let position = self.cursor?;
        let width = self.size.width as f64;
        let height = self.size.height as f64;
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        let scale = (width / LOGICAL_W as f64).min(height / LOGICAL_H as f64);
        let offset_x = (width - LOGICAL_W as f64 * scale) / 2.0;
        let offset_y = (height - LOGICAL_H as f64 * scale) / 2.0;
        Some((
            ((position.x - offset_x) / scale) as i32,
            ((position.y - offset_y) / scale) as i32,
        ))
    }

    fn present(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let Some(surface) = self.surface.as_mut() else {
            return;
        };
        let size = window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return;
        };
        if surface.resize(width, height).is_err() {
            return;
        }
        let Ok(mut buffer) = surface.buffer_mut() else {
            return;
        };

        let frame = self.game.draw();
        let logical_w = LOGICAL_W as f64;
        let logical_h = LOGICAL_H as f64;
        let scale = (size.width as f64 / logical_w).min(size.height as f64 / logical_h);
        let drawn_w = logical_w * scale;
        let drawn_h = logical_h * scale;
        let offset_x = (size.width as f64 - drawn_w) / 2.0;
        let offset_y = (size.height as f64 - drawn_h) / 2.0;

        for y in 0..size.height {
            for x in 0..size.width {
                let source_x = ((x as f64 - offset_x) / scale).floor();
                let source_y = ((y as f64 - offset_y) / scale).floor();
                let pixel = if source_x >= 0.0
                    && source_y >= 0.0
                    && source_x < logical_w
                    && source_y < logical_h
                {
                    let colour =
                        frame.pixels[source_y as usize * frame.width as usize + source_x as usize];
                    ((colour[0] as u32) << 16) | ((colour[1] as u32) << 8) | colour[2] as u32
                } else {
                    0
                };
                buffer[(y * size.width + x) as usize] = pixel;
            }
        }
        let _ = buffer.present();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title(format!(
                "FreeDKII - Level {}: {}",
                self.game.world.level + 1,
                self.game.world.level_name()
            ))
            .with_inner_size(LogicalSize::new(LOGICAL_W as f64, LOGICAL_H as f64))
            .with_min_inner_size(LogicalSize::new(640.0, 360.0));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(error) => {
                self.fatal = Some(format!("cannot create the game window: {error}"));
                event_loop.exit();
                return;
            }
        };
        let context = match softbuffer::Context::new(window.clone()) {
            Ok(context) => context,
            Err(error) => {
                self.fatal = Some(format!("cannot connect to the display: {error}"));
                event_loop.exit();
                return;
            }
        };
        let surface = match softbuffer::Surface::new(&context, window.clone()) {
            Ok(surface) => surface,
            Err(error) => {
                self.fatal = Some(format!("cannot create the drawing surface: {error}"));
                event_loop.exit();
                return;
            }
        };
        self.size = window.inner_size();
        self.window = Some(window);
        self.context = Some(context);
        self.surface = Some(surface);
        self.last_frame = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                self.size = size;
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(window) = &self.window {
                    self.size = window.inner_size();
                }
            }
            WindowEvent::RedrawRequested => self.present(),
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(position);
                if let Some((x, y)) = self.logical_cursor() {
                    self.game.hover_at(x, y);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = None;
                self.game.hover = None;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if let Some((x, y)) = self.logical_cursor() {
                    match state {
                        ElementState::Pressed => {
                            let click = match button {
                                MouseButton::Right => Click::Right,
                                _ => Click::Left,
                            };
                            self.game.press(x, y, click);
                        }
                        ElementState::Released => self.game.release(x, y),
                    }
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let direction = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(position) => position.y as f32,
                };
                if direction.abs() > 0.1 {
                    self.game
                        .cycle_selection(if direction > 0.0 { 1 } else { -1 });
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return;
                }
                match &event.logical_key {
                    Key::Named(NamedKey::Escape) => event_loop.exit(),
                    Key::Named(NamedKey::Space) => self.game.toggle_pause(),
                    Key::Named(NamedKey::Tab) => self.game.cycle_selection(1),
                    Key::Named(NamedKey::F5) => self.game.quicksave(),
                    Key::Named(NamedKey::F9) => self.game.quickload(),
                    Key::Character(text) => {
                        self.game.key(text);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f64();
        self.last_frame = now;
        self.game.update(dt);
        if let Some(window) = &self.window {
            if self.shown_level != self.game.world.level {
                self.shown_level = self.game.world.level;
                window.set_title(&format!(
                    "FreeDKII - Level {}: {}",
                    self.game.world.level + 1,
                    self.game.world.level_name()
                ));
            }
            window.request_redraw();
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(now + Duration::from_millis(16)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isometric_projection_round_trips() {
        for (x, y) in [(0, 0), (5, 7), (39, 23), (12, 0), (0, 12)] {
            let (px, py) = tile_centre(x, y);
            assert_eq!(screen_to_tile(px, py), (x, y), "tile {x},{y}");
        }
    }

    #[test]
    fn a_frame_draws_the_dungeon_and_the_panel() {
        let game = Game::new(&GuiOptions {
            seed: 3,
            level: 0,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
        });
        let frame = game.draw();
        assert_eq!(frame.width, LOGICAL_W);
        assert_eq!(frame.height, LOGICAL_H);
        // Gold title on the stone panel.
        let title = frame.pixels[(20 * LOGICAL_W + SIDEBAR_X + 16) as usize];
        assert_ne!(title, PANEL);
        // The dungeon is not a blank field.
        let unique = frame
            .pixels
            .iter()
            .filter(|pixel| **pixel != PANEL_DARK)
            .count();
        assert!(unique > LOGICAL_W as usize * 100);
    }
}
