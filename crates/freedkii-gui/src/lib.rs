//! FreeDKII's native window front end.
//!
//! The layout follows the original's shape rather than a desktop sidebar:
//! a thin status strip on top, a nearly full-screen isometric dungeon, and a
//! bottom command bar with a circular minimap, mode tabs, an icon palette and
//! the selected tool's details.
//!
//! Window creation uses `winit`, presentation uses `softbuffer`, and text uses
//! the 8x8 bitmap font in `font8x8`. The isometric projection, camera, all art,
//! panel layout and game loop are ordinary safe Rust in this crate.

#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::fs;
use std::io::Cursor;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use font8x8::{UnicodeFonts, BASIC_FONTS};
use freedkii_audio::{Cue, Music, Track};
use freedkii_core::{
    script::Subject, Crate, Creature, CreatureKind, Difficulty, Door, DoorKind, GameEvent, GoldPile,
    Hero, HeroKind, Outcome, PlacedSpecial, PlacedSpellbook, PossessedTarget, Prisoner, ResearchTarget, RoomKind,
    RollingBoulder, RoomObject, SacrificeOutcome,
    Spell, Tile, Trap, TrapKind, World,
};
use freedkii_render::Framebuffer;
use freedkii_render::{creature_colour, room_colour};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

mod font;
mod font_face;
mod movie;

use font::Bf4;
use movie::Movie;

// ---------------------------------------------------------------------------
// Layout and palette
// ---------------------------------------------------------------------------

/// Width of the whole logical frame.
pub const LOGICAL_W: i32 = 1280;
/// Height of the whole logical frame.
pub const LOGICAL_H: i32 = 720;
/// Height of the top status strip.
pub const TOP_H: i32 = 48;
/// Height of the bottom command bar.
pub const BOTTOM_H: i32 = 132;
/// Top of the viewport.
pub const VIEW_Y: i32 = TOP_H;
/// Height of the viewport.
pub const VIEW_H: i32 = LOGICAL_H - TOP_H - BOTTOM_H;
/// Width of the viewport.
pub const VIEW_W: i32 = LOGICAL_W;
const VIEW_CX: i32 = LOGICAL_W / 2;
const VIEW_CY: i32 = VIEW_Y + VIEW_H / 2;

/// Tile half-width at each zoom level.
const ZOOMS: [(i32, i32); 3] = [(15, 8), (20, 11), (26, 14)];

const GOLD: [u8; 4] = [220, 180, 96, 255];
const FLASH: [u8; 4] = [255, 240, 170, 255];
const GOLD_DARK: [u8; 4] = [118, 84, 40, 255];
const PARCHMENT: [u8; 4] = [236, 224, 198, 255];
const DIM: [u8; 4] = [166, 150, 126, 255];
const PANEL: [u8; 4] = [40, 32, 28, 255];
const PANEL_DARK: [u8; 4] = [22, 17, 14, 255];
const PANEL_LIGHT: [u8; 4] = [66, 54, 44, 255];
const RED: [u8; 4] = [202, 58, 52, 255];
const GREEN: [u8; 4] = [116, 194, 112, 255];
const VOID: [u8; 4] = [11, 8, 7, 255];

/// Options for one GUI session.
#[derive(Clone, Debug)]
pub struct GuiOptions {
    /// World seed.
    pub seed: u64,
    /// Campaign level, 0-based.
    pub level: u32,
    /// Which map part of a split level to open: 0 for the first, 1 for `b`.
    pub part: u8,
    /// A shipped map to open as its own game, instead of a campaign realm.
    /// The name is resolved like `freedkii play --map`: `Alcatraz`,
    /// `King Of The Hill`, `Secret1`. It also suppresses the campaign
    /// cutscenes, which belong to realms.
    pub map: Option<String>,
    /// Difficulty.
    pub difficulty: Difficulty,
    /// Whether to play event cues.
    pub sound: bool,
    /// If set, render one frame to this PNG and exit without opening a window.
    pub screenshot: Option<PathBuf>,
    /// `Data/editor/maps` from the player's copy. When present, the level is
    /// played on the original map instead of a generated one.
    pub maps: Option<PathBuf>,
    /// Whether to play the shipped `.tgq` cutscenes when FFmpeg is installed.
    pub movies: bool,
    /// Whether to open on the front end's main menu instead of a level.
    pub menu: bool,
}

/// Open the native window, or write the screenshot requested in `options`.
pub fn run(options: GuiOptions) -> Result<(), String> {
    // A player who names a map gets an error, not a silent fallback to a
    // generated realm: the map is loaded before the window opens.
    if let Some(name) = options.map.as_deref() {
        let dir = options
            .maps
            .as_deref()
            .ok_or_else(|| "no install found; pass --maps DIR".to_string())?;
        freedkii_level::load_named(dir, name)
            .and_then(|loaded| loaded.to_map_world(options.seed, options.difficulty))
            .map_err(|error| format!("cannot open map {name}: {error}"))?;
    }
    if let Some(path) = options.screenshot.clone() {
        let mut game = Game::new(&options);
        // A screenshot shows the level, not the films and briefing before it.
        game.begin_level();
        let canvas = game.draw();
        let frame = Framebuffer {
            width: canvas.width as usize,
            height: canvas.height as usize,
            pixels: canvas.pixels,
        };
        fs::write(&path, freedkii_render::png_bytes(&frame))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        println!(
            "Wrote {} ({}x{} pixels, {})",
            path.display(),
            frame.width,
            frame.height,
            game.world.title()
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
            pixels: vec![VOID; (width * height) as usize],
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

    /// Fill a rectangle with a vertical gradient from `top` to `bottom`.
    fn vgrad(&mut self, x: i32, y: i32, w: i32, h: i32, top: [u8; 4], bottom: [u8; 4]) {
        let span = (h - 1).max(1) as f64;
        for row in 0..h {
            let t = row as f64 / span;
            let mix = |a: u8, b: u8| (a as f64 * (1.0 - t) + b as f64 * t).round() as u8;
            let colour = [
                mix(top[0], bottom[0]),
                mix(top[1], bottom[1]),
                mix(top[2], bottom[2]),
                mix(top[3], bottom[3]),
            ];
            self.rect(x, y + row, w, 1, colour);
        }
    }

    /// Blend a solid triangle, for soft shadows that let the floor show
    /// through rather than cutting a flat hole in it.
    fn blend_triangle(&mut self, points: [(i32, i32); 3], colour: [u8; 4], alpha: u8) {
        let [(x0, y0), (x1, y1), (x2, y2)] = points;
        let min_y = y0.min(y1).min(y2).max(0);
        let max_y = y0.max(y1).max(y2).min(self.height - 1);
        let edges = [(x0, y0, x1, y1), (x1, y1, x2, y2), (x2, y2, x0, y0)];
        for y in min_y..=max_y {
            let mut left = i32::MAX;
            let mut right = i32::MIN;
            for (xa, ya, xb, yb) in edges {
                if ya == yb {
                    if ya != y {
                        continue;
                    }
                    left = left.min(xa).min(xb);
                    right = right.max(xa).max(xb);
                } else if (ya <= y && y <= yb) || (yb <= y && y <= ya) {
                    let t = (y - ya) as f64 / (yb - ya) as f64;
                    let x = xa as f64 + (xb - xa) as f64 * t;
                    left = left.min(x.floor() as i32);
                    right = right.max(x.ceil() as i32);
                }
            }
            if left <= right {
                for x in left.max(0)..=right.min(self.width - 1) {
                    self.blend(x, y, colour, alpha);
                }
            }
        }
    }

    /// A soft shadow gradient along the top or bottom of the viewport.
    fn shade_band(&mut self, top: bool, y: i32, height: i32, colour: [u8; 4], strength: f64) {
        for row in 0..height {
            let t = row as f64 / (height - 1).max(1) as f64;
            let alpha = ((1.0 - t) * strength).clamp(0.0, 1.0) * 255.0;
            let py = if top { y + row } else { y + height - 1 - row };
            for x in 0..self.width {
                self.blend(x, py, colour, alpha as u8);
            }
        }
    }

    /// Centred text with an offset shadow, so a bright plate never swallows
    /// the label sitting on it.
    fn text_auto_centred_shadow(
        &mut self,
        font: Option<&Bf4>,
        cx: i32,
        y: i32,
        text: &str,
        fallback_scale: i32,
        colour: [u8; 4],
    ) {
        for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (2, 2)] {
            self.text_auto_centred(
                font,
                cx + dx,
                y + dy,
                text,
                fallback_scale,
                [12, 8, 6, 235],
            );
        }
        self.text_auto_centred(font, cx, y, text, fallback_scale, colour);
    }

    /// Right-aligned [`Canvas::text_auto`].
    fn text_auto_right(
        &mut self,
        font: Option<&Bf4>,
        right: i32,
        y: i32,
        text: &str,
        fallback_scale: i32,
        colour: [u8; 4],
    ) {
        let width = match font {
            Some(font) => font.measure(text, 1),
            None => text.chars().count() as i32 * 8 * fallback_scale.max(1),
        };
        self.text_auto(font, right - width, y, text, fallback_scale, colour);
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

    /// Fill a triangle with a flat colour, scanline by scanline.
    fn triangle(&mut self, points: [(i32, i32); 3], colour: [u8; 4]) {
        let [(x0, y0), (x1, y1), (x2, y2)] = points;
        let min_y = y0.min(y1).min(y2).max(0);
        let max_y = y0.max(y1).max(y2).min(self.height - 1);
        let edges = [(x0, y0, x1, y1), (x1, y1, x2, y2), (x2, y2, x0, y0)];
        for y in min_y..=max_y {
            let mut left = i32::MAX;
            let mut right = i32::MIN;
            for (xa, ya, xb, yb) in edges {
                if ya == yb {
                    if ya != y {
                        continue;
                    }
                    left = left.min(xa).min(xb);
                    right = right.max(xa).max(xb);
                } else if (ya <= y && y <= yb) || (yb <= y && y <= ya) {
                    let t = (y - ya) as f64 / (yb - ya) as f64;
                    let x = xa as f64 + (xb - xa) as f64 * t;
                    left = left.min(x.floor() as i32);
                    right = right.max(x.ceil() as i32);
                }
            }
            if left <= right {
                self.hline(left.max(0), right.min(self.width - 1), y, colour);
            }
        }
    }

    fn ring(&mut self, cx: i32, cy: i32, radius: i32, thickness: i32, colour: [u8; 4]) {
        let inner = (radius - thickness).max(0);
        let outer2 = radius * radius;
        let inner2 = inner * inner;
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let d2 = dx * dx + dy * dy;
                if d2 <= outer2 && d2 >= inner2 {
                    self.put(cx + dx, cy + dy, colour);
                }
            }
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

    /// Add a soft radial light, in place.
    fn light(&mut self, cx: i32, cy: i32, radius: i32, colour: [u8; 4], strength: f64) {
        for y in (cy - radius)..=(cy + radius) {
            for x in (cx - radius)..=(cx + radius) {
                let dx = (x - cx) as f64;
                let dy = (y - cy) as f64;
                let distance = (dx * dx + dy * dy).sqrt();
                if distance >= radius as f64 {
                    continue;
                }
                let factor = (1.0 - distance / radius as f64).powi(2) * strength;
                if x < 0 || y < 0 || x >= self.width || y >= self.height {
                    continue;
                }
                let pixel = &mut self.pixels[(y * self.width + x) as usize];
                let mix =
                    |base: u8, add: u8| (base as f64 + add as f64 * factor).clamp(0.0, 255.0) as u8;
                pixel[0] = mix(pixel[0], colour[0]);
                pixel[1] = mix(pixel[1], colour[1]);
                pixel[2] = mix(pixel[2], colour[2]);
            }
        }
    }

    /// Blend one source-over pixel at `alpha` coverage.
    fn blend(&mut self, x: i32, y: i32, colour: [u8; 4], alpha: u8) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let alpha = alpha as u32 * colour[3] as u32 / 255;
        if alpha == 0 {
            return;
        }
        let pixel = &mut self.pixels[(y * self.width + x) as usize];
        let mix = |base: u8, over: u8| {
            ((base as u32 * (255 - alpha) + over as u32 * alpha) / 255) as u8
        };
        pixel[0] = mix(pixel[0], colour[0]);
        pixel[1] = mix(pixel[1], colour[1]);
        pixel[2] = mix(pixel[2], colour[2]);
        pixel[3] = pixel[3].max(alpha as u8);
    }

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

    /// Draw with a shipped font, falling back to the built-in one when the
    /// install does not ship it.
    fn text_auto(
        &mut self,
        font: Option<&Bf4>,
        x: i32,
        y: i32,
        text: &str,
        fallback_scale: i32,
        colour: [u8; 4],
    ) {
        match font {
            Some(font) => font.draw(self, x, y, text, 1, colour),
            None => self.text(x, y, text, fallback_scale, colour),
        }
    }

    /// Centred [`Canvas::text_auto`].
    fn text_auto_centred(
        &mut self,
        font: Option<&Bf4>,
        cx: i32,
        y: i32,
        text: &str,
        fallback_scale: i32,
        colour: [u8; 4],
    ) {
        match font {
            Some(font) => font.draw_centred(self, cx, y, text, 1, colour),
            None => self.text_centred(cx, y, text, fallback_scale, colour),
        }
    }

    /// Fill a parallelogram with an original texture under an affine map.
    ///
    /// The four screen points must form a parallelogram in the order
    /// `p0, p1, p2, p3`; the matching `uv` entries give each corner's texture
    /// coordinate. The texture repeats and is sampled bilinearly, then
    /// modulated by `tint` so one stone texture can serve every tile colour,
    /// and finally shaded by `delta` for the faces' lighting.
    fn textured_quad(
        &mut self,
        quad: &[(i32, i32); 4],
        uv: &[(f64, f64); 4],
        art: &Art,
        tint: [u8; 4],
        delta: i32,
    ) {
        if art.width == 0 || art.height == 0 {
            return;
        }
        // p(s, t) = p0 + s * (p1 - p0) + t * (p3 - p0)
        let e1x = (quad[1].0 - quad[0].0) as f64;
        let e1y = (quad[1].1 - quad[0].1) as f64;
        let e2x = (quad[3].0 - quad[0].0) as f64;
        let e2y = (quad[3].1 - quad[0].1) as f64;
        let det = e1x * e2y - e2x * e1y;
        if det.abs() < 1e-9 {
            return;
        }
        let inv = 1.0 / det;
        let mut min_x = i32::MAX;
        let mut max_x = i32::MIN;
        let mut min_y = i32::MAX;
        let mut max_y = i32::MIN;
        for (x, y) in quad {
            min_x = min_x.min(*x);
            max_x = max_x.max(*x);
            min_y = min_y.min(*y);
            max_y = max_y.max(*y);
        }
        min_x = min_x.max(0);
        min_y = min_y.max(0);
        max_x = max_x.min(self.width - 1);
        max_y = max_y.min(self.height - 1);
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let dx = (x - quad[0].0) as f64;
                let dy = (y - quad[0].1) as f64;
                let s = (dx * e2y - e2x * dy) * inv;
                let t = (e1x * dy - dx * e1y) * inv;
                if !(-0.002..=1.002).contains(&s) || !(-0.002..=1.002).contains(&t) {
                    continue;
                }
                let u = uv[0].0 + s * (uv[1].0 - uv[0].0) + t * (uv[3].0 - uv[0].0);
                let v = uv[0].1 + s * (uv[1].1 - uv[0].1) + t * (uv[3].1 - uv[0].1);
                let texel = art.sample(u, v);
                let luminance = (texel[0] as f64 * 0.299
                    + texel[1] as f64 * 0.587
                    + texel[2] as f64 * 0.114)
                    / 255.0;
                // The shipped textures are neutral stone; their luminance
                // becomes grain over the tile's own colour, normalized by the
                // texture's mean so a tile keeps its own brightness.
                let detail = (luminance / art.mean.max(0.05)).clamp(0.4, 2.0);
                let colour = [
                    (tint[0] as f64 * detail).clamp(0.0, 255.0) as u8,
                    (tint[1] as f64 * detail).clamp(0.0, 255.0) as u8,
                    (tint[2] as f64 * detail).clamp(0.0, 255.0) as u8,
                    255,
                ];
                self.put(x, y, shade(colour, delta));
            }
        }
    }

    /// Blend a translucent rectangle over what is already drawn.
    fn blend_rect(&mut self, x: i32, y: i32, width: i32, height: i32, colour: [u8; 4]) {
        let alpha = colour[3] as u32;
        if alpha == 0 {
            return;
        }
        for row in y..y + height {
            for column in x..x + width {
                if column < 0 || row < 0 || column >= self.width || row >= self.height {
                    continue;
                }
                let at = (row * self.width + column) as usize;
                let under = self.pixels[at];
                let mix = |over: u8, under: u8| {
                    ((over as u32 * alpha + under as u32 * (255 - alpha)) / 255) as u8
                };
                self.pixels[at] = [
                    mix(colour[0], under[0]),
                    mix(colour[1], under[1]),
                    mix(colour[2], under[2]),
                    255,
                ];
            }
        }
    }

    /// Blit a pack sprite standing on `base_y`, scaled to `height` pixels.
    fn sprite_standing(&mut self, art: &Art, cx: i32, base_y: i32, height: i32) {
        if art.width == 0 || art.height == 0 || height <= 0 {
            return;
        }
        let width = ((art.width as f64 * height as f64 / art.height as f64).round() as i32).max(1);
        self.art_alpha(art, cx - width / 2, base_y - height, width, height);
    }

    /// Blit a decoded original sprite, nearest-neighbour scaled and
    /// alpha-blended so its cut-out edges stay clean.
    fn sprite(&mut self, art: &Art, x: i32, y: i32, scale: i32) {
        let scale = scale.max(1);
        for row in 0..art.height as i32 * scale {
            for column in 0..art.width as i32 * scale {
                let source = (row / scale) as usize * art.width as usize + (column / scale) as usize;
                let pixel = art.pixels[source];
                let px = x + column;
                let py = y + row;
                if pixel[3] == 0 || px < 0 || py < 0 || px >= self.width || py >= self.height {
                    continue;
                }
                let at = (py * self.width + px) as usize;
                if pixel[3] == 255 {
                    self.pixels[at] = pixel;
                    continue;
                }
                let alpha = pixel[3] as u32;
                let mix = |source: u8, under: u8| {
                    ((source as u32 * alpha + under as u32 * (255 - alpha)) / 255) as u8
                };
                let under = self.pixels[at];
                self.pixels[at] = [
                    mix(pixel[0], under[0]),
                    mix(pixel[1], under[1]),
                    mix(pixel[2], under[2]),
                    255,
                ];
            }
        }
    }

    /// Blit a decoded original picture over what is drawn, respecting its
    /// alpha, scaled to fit the given box.
    fn art_alpha(&mut self, art: &Art, x: i32, y: i32, width: i32, height: i32) {
        if art.width == 0 || art.height == 0 || width <= 0 || height <= 0 {
            return;
        }
        let scale = (width as f64 / art.width as f64).min(height as f64 / art.height as f64);
        let drawn_w = ((art.width as f64 * scale).round() as i32).max(1);
        let drawn_h = ((art.height as f64 * scale).round() as i32).max(1);
        let left = x + (width - drawn_w) / 2;
        let top = y + (height - drawn_h) / 2;
        for row in 0..drawn_h {
            for column in 0..drawn_w {
                let source_x = column * art.width as i32 / drawn_w;
                let source_y = row * art.height as i32 / drawn_h;
                let pixel = art.pixels[source_y as usize * art.width as usize + source_x as usize];
                let px = left + column;
                let py = top + row;
                if pixel[3] == 0 || px < 0 || py < 0 || px >= self.width || py >= self.height {
                    continue;
                }
                let at = (py * self.width + px) as usize;
                if pixel[3] == 255 {
                    self.pixels[at] = pixel;
                    continue;
                }
                let alpha = pixel[3] as u32;
                let mix = |source: u8, under: u8| {
                    ((source as u32 * alpha + under as u32 * (255 - alpha)) / 255) as u8
                };
                let under = self.pixels[at];
                self.pixels[at] = [
                    mix(pixel[0], under[0]),
                    mix(pixel[1], under[1]),
                    mix(pixel[2], under[2]),
                    255,
                ];
            }
        }
    }

    /// Blit a decoded original icon, scaled to fit the given box.
    fn art(&mut self, art: &Art, x: i32, y: i32, width: i32, height: i32) {
        if art.width == 0 || art.height == 0 || width <= 0 || height <= 0 {
            return;
        }
        let scale = (width as f64 / art.width as f64).min(height as f64 / art.height as f64);
        let drawn_w = ((art.width as f64 * scale).round() as i32).max(1);
        let drawn_h = ((art.height as f64 * scale).round() as i32).max(1);
        let left = x + (width - drawn_w) / 2;
        let top = y + (height - drawn_h) / 2;
        for row in 0..drawn_h {
            for column in 0..drawn_w {
                let source_x = column * art.width as i32 / drawn_w;
                let source_y = row * art.height as i32 / drawn_h;
                let pixel = art.pixels[source_y as usize * art.width as usize + source_x as usize];
                if pixel[3] >= 96 {
                    self.put(left + column, top + row, pixel);
                }
            }
        }
    }
}

/// One decoded original UI icon.
#[derive(Clone, Debug)]
struct Art {
    width: u16,
    height: u16,
    pixels: Vec<[u8; 4]>,
    /// Mean luminance in 0..1, so the texture can modulate a tile colour
    /// without making it darker or lighter on average.
    mean: f64,
}

impl Art {
    /// The central region of the image, dropping a border that would repeat
    /// visibly when the texture tiles.
    fn cropped(&self, inset: u16) -> Art {
        let width = self.width.saturating_sub(inset.saturating_mul(2));
        let height = self.height.saturating_sub(inset.saturating_mul(2));
        if width == 0 || height == 0 {
            return self.clone();
        }
        let mut pixels = Vec::with_capacity(width as usize * height as usize);
        for row in 0..height as usize {
            let start = (row + inset as usize) * self.width as usize + inset as usize;
            pixels.extend_from_slice(&self.pixels[start..start + width as usize]);
        }
        let mean = luminance_mean(&pixels);
        Art {
            width,
            height,
            pixels,
            mean,
        }
    }

    /// Bilinear sample with wrapping in both axes.
    fn sample(&self, u: f64, v: f64) -> [u8; 4] {
        let width = self.width as f64;
        let height = self.height as f64;
        let x = u.rem_euclid(1.0) * width - 0.5;
        let y = v.rem_euclid(1.0) * height - 0.5;
        let x0 = x.floor();
        let y0 = y.floor();
        let fx = x - x0;
        let fy = y - y0;
        let xi = |offset: f64| {
            ((x0 + offset) as i64).rem_euclid(self.width as i64) as usize
        };
        let yi = |offset: f64| {
            ((y0 + offset) as i64).rem_euclid(self.height as i64) as usize
        };
        let texel = |px: usize, py: usize| self.pixels[py * self.width as usize + px];
        let a = texel(xi(0.0), yi(0.0));
        let b = texel(xi(1.0), yi(0.0));
        let c = texel(xi(0.0), yi(1.0));
        let d = texel(xi(1.0), yi(1.0));
        let mut out = [0u8; 4];
        for channel in 0..3 {
            let top = a[channel] as f64 * (1.0 - fx) + b[channel] as f64 * fx;
            let bottom = c[channel] as f64 * (1.0 - fx) + d[channel] as f64 * fx;
            out[channel] = (top * (1.0 - fy) + bottom * fy).clamp(0.0, 255.0) as u8;
        }
        out[3] = 255;
        out
    }

    fn decode(bytes: &[u8]) -> Option<Art> {
        let decoder = png::Decoder::new(Cursor::new(bytes));
        let mut reader = decoder.read_info().ok()?;
        let mut buffer = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buffer).ok()?;
        let width = u16::try_from(info.width).ok()?;
        let height = u16::try_from(info.height).ok()?;
        // Icons are small; the front end's 640x480 backdrops need room too.
        if width == 0 || height == 0 || width > 2048 || height > 2048 {
            return None;
        }
        let colour = reader.info().color_type;
        let channels = match colour {
            png::ColorType::Rgba => 4,
            png::ColorType::Rgb => 3,
            png::ColorType::Grayscale => 1,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Indexed => return None,
        };
        let needed = width as usize * height as usize * channels;
        let data = buffer.get(..needed)?;
        let mut pixels = Vec::with_capacity(width as usize * height as usize);
        for chunk in data.chunks_exact(channels) {
            let pixel = match colour {
                png::ColorType::Rgba => [chunk[0], chunk[1], chunk[2], chunk[3]],
                png::ColorType::Rgb => [chunk[0], chunk[1], chunk[2], 255],
                png::ColorType::Grayscale => [chunk[0], chunk[0], chunk[0], 255],
                png::ColorType::GrayscaleAlpha => [chunk[0], chunk[0], chunk[0], chunk[1]],
                png::ColorType::Indexed => return None,
            };
            pixels.push(pixel);
        }
        let mean = luminance_mean(&pixels);
        Some(Art {
            width,
            height,
            pixels,
            mean,
        })
    }
}

fn luminance_mean(pixels: &[[u8; 4]]) -> f64 {
    if pixels.is_empty() {
        return 0.5;
    }
    let total: f64 = pixels
        .iter()
        .map(|p| {
            (p[0] as f64 * 0.299 + p[1] as f64 * 0.587 + p[2] as f64 * 0.114) / 255.0
        })
        .sum();
    total / pixels.len() as f64
}

/// Original art generated for FreeDKII by `tools/fal_art.py`.
///
/// The pack is laid out as `assets/art/<set>/<name>.png`, and a sprite's key is
/// `<set>.<name>` (`creature.imp`, `tile.rock`, `room.treasury`).  Nothing in
/// it is copied from a retail install, so a shipped build can draw the whole
/// dungeon from this pack alone.  When the pack is absent the retail and
/// procedural paths stay in place, which keeps a bare checkout playable.
#[derive(Clone, Debug, Default)]
struct ArtPack {
    sprites: Vec<(String, Art)>,
}

impl ArtPack {
    /// Find and load the pack beside the working directory or the executable.
    fn load() -> Option<ArtPack> {
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Ok(cwd) = std::env::current_dir() {
            roots.push(cwd);
        }
        if let Ok(exe) = std::env::current_exe() {
            let mut dir = exe.parent().map(Path::to_path_buf);
            for _ in 0..5 {
                let Some(current) = dir else { break };
                roots.push(current.clone());
                dir = current.parent().map(Path::to_path_buf);
            }
        }
        roots
            .into_iter()
            .find_map(|root| ArtPack::load_from(&root.join("assets").join("art")))
    }

    /// Load every PNG under `root`, keyed by its set and file name.
    fn load_from(root: &Path) -> Option<ArtPack> {
        let mut sprites = Vec::new();
        for (set, prefix) in [
            ("tiles", "tile"),
            ("rooms", "room"),
            ("creatures", "creature"),
            ("heroes", "hero"),
            ("traps", "trap"),
            ("doors", "door"),
            ("props", "prop"),
            ("front", "front"),
            ("icon_room", "icon_room"),
            ("icon_creature", "icon_creature"),
            ("icon_spell", "icon_spell"),
            ("icon_tab", "icon_tab"),
        ] {
            let Ok(entries) = fs::read_dir(root.join(set)) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|extension| extension.to_str()) != Some("png") {
                    continue;
                }
                let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
                    continue;
                };
                let Ok(bytes) = fs::read(&path) else { continue };
                let Some(art) = Art::decode(&bytes) else { continue };
                sprites.push((format!("{prefix}.{name}"), art));
            }
        }
        if sprites.is_empty() {
            None
        } else {
            Some(ArtPack { sprites })
        }
    }

    fn sprite(&self, key: &str) -> Option<&Art> {
        self.sprites
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, art)| art)
    }

    /// The floor or wall texture for a tile, when the pack has one.
    fn tile_art(&self, tile: Tile) -> Option<&Art> {
        let key = match tile {
            Tile::Rock => "tile.rock",
            Tile::Gold => "tile.gold",
            Tile::Gems => "tile.gems",
            Tile::Dirt => "tile.dirt",
            Tile::Water => "tile.water",
            Tile::Lava => "tile.lava",
            Tile::WoodenBridge => "tile.wooden_bridge",
            Tile::StoneBridge => "tile.stone_bridge",
            Tile::Floor => "tile.floor",
            Tile::Door => "tile.door",
            Tile::Heart => "tile.heart",
            Tile::HeroGate => "tile.hero_gate",
            // Portals are drawn from their own mesh, not a floor texture.
            Tile::Portal | Tile::ClaimedPortal => return None,
            Tile::ManaVault => "tile.gems",
            _ => return tile.room().and_then(|room| self.sprite(room_key(room))),
        };
        self.sprite(key)
    }

    /// The generated panel icon for a build slot, when the pack has one.
    ///
    /// Rooms, creatures and spells have their own square icons; the workshop
    /// reuses the trap and door sprites, which already read at that size.
    fn icon(&self, mode: Mode, index: usize) -> Option<&Art> {
        let key = match mode {
            Mode::Creatures => {
                let kind = *CreatureKind::ALL.get(index)?;
                format!("icon_creature.{}", pack_name(creature_key(kind)))
            }
            Mode::Rooms => {
                let room = *RoomKind::ALL.get(index)?;
                format!("icon_room.{}", pack_name(room_key(room)))
            }
            Mode::Spells => {
                let spell = *Spell::ALL.get(index)?;
                format!("icon_spell.{}", spell_icon_name(spell))
            }
            Mode::Workshop => {
                return match TrapKind::ALL.get(index) {
                    Some(trap) => self.sprite(trap_key(*trap)),
                    None => {
                        let door = *DoorKind::ALL.get(index - TrapKind::ALL.len())?;
                        self.sprite(door_key(door))
                    }
                };
            }
            _ => return None,
        };
        self.sprite(&key)
    }

    /// The generated tab icon for a panel page.
    fn tab_icon(&self, mode: Mode) -> Option<&Art> {
        let name = match mode {
            Mode::Creatures => "creatures",
            Mode::Rooms => "rooms",
            Mode::Spells => "spells",
            Mode::Workshop => "workshop",
            _ => return None,
        };
        self.sprite(&format!("icon_tab.{name}"))
    }

    fn creature_art(&self, kind: CreatureKind) -> Option<&Art> {
        self.sprite(creature_key(kind))
    }

    fn hero_art(&self, kind: HeroKind) -> Option<&Art> {
        self.sprite(hero_key(kind))
    }
}

/// The pack name of a trap's sprite, which its workshop icon reuses.
fn trap_key(kind: TrapKind) -> &'static str {
    match kind {
        TrapKind::Spike => "trap.spike",
        TrapKind::Lightning => "trap.lightning",
        TrapKind::Gas => "trap.gas",
        TrapKind::Fireburst => "trap.fireburst",
        TrapKind::Boulder => "trap.boulder",
        TrapKind::Alarm => "trap.alarm",
        TrapKind::Sentry => "trap.sentry",
        TrapKind::Freeze => "trap.freeze",
        TrapKind::Fear => "trap.fear",
        TrapKind::Trigger => "trap.trigger",
        TrapKind::GuardPost => "trap.guard_post",
    }
}

/// The pack name of a door's sprite, which its workshop icon reuses.
fn door_key(kind: DoorKind) -> &'static str {
    match kind {
        DoorKind::Wooden => "door.wooden",
        DoorKind::Steel => "door.steel",
        DoorKind::Braced => "door.braced",
        DoorKind::Magic => "door.magic",
        DoorKind::Secret => "door.secret",
        DoorKind::Barricade => "door.barricade",
        DoorKind::HeroBarricade => "door.hero_barricade",
        DoorKind::HeroPortcullis => "door.hero_portcullis",
    }
}

/// The file name inside a pack set, given a whole pack key.
fn pack_name(key: &str) -> &str {
    key.split_once('.').map(|(_, name)| name).unwrap_or(key)
}

/// The pack name of a spell's book icon.
fn spell_icon_name(spell: Spell) -> &'static str {
    match spell {
        Spell::SightOfEvil => "sight_of_evil",
        Spell::CallToArms => "call_to_arms",
        Spell::Thunderbolt => "thunderbolt",
        Spell::OneShotReaper => "one_shot_reaper",
        Spell::Heal => "heal",
        Spell::Tremor => "tremor",
        Spell::Chicken => "chicken",
        Spell::CreateGold => "create_gold",
        Spell::Inferno => "inferno",
        Spell::Turncoat => "turncoat",
        Spell::SummonHorny => "summon_horny",
        Spell::Possession => "possession",
        Spell::CreateImp => "create_imp",
    }
}

/// The pack name of a room's floor.
fn room_key(room: RoomKind) -> &'static str {
    match room {
        RoomKind::Treasury => "room.treasury",
        RoomKind::Lair => "room.lair",
        RoomKind::TrainingRoom => "room.training_room",
        RoomKind::Hatchery => "room.hatchery",
        RoomKind::Library => "room.library",
        RoomKind::GuardRoom => "room.guard_room",
        RoomKind::Workshop => "room.workshop",
        RoomKind::Casino => "room.casino",
        RoomKind::Temple => "room.temple",
        RoomKind::Prison => "room.prison",
        RoomKind::CombatPit => "room.combat_pit",
        RoomKind::Graveyard => "room.graveyard",
        RoomKind::TortureChamber => "room.torture_chamber",
        RoomKind::WoodenBridge => "room.wooden_bridge",
        RoomKind::StoneBridge => "room.stone_bridge",
        RoomKind::DungeonHeart => "room.dungeon_heart",
    }
}

/// The pack name of a creature.
fn creature_key(kind: CreatureKind) -> &'static str {
    match kind {
        CreatureKind::Imp => "creature.imp",
        CreatureKind::Goblin => "creature.goblin",
        CreatureKind::Skeleton => "creature.skeleton",
        CreatureKind::Warlock => "creature.warlock",
        CreatureKind::DarkElf => "creature.dark_elf",
        CreatureKind::Mistress => "creature.mistress",
        CreatureKind::Troll => "creature.troll",
        CreatureKind::Salamander => "creature.salamander",
        CreatureKind::Vampire => "creature.vampire",
        CreatureKind::BileDemon => "creature.bile_demon",
        CreatureKind::BlackKnight => "creature.black_knight",
        CreatureKind::DarkAngel => "creature.dark_angel",
        CreatureKind::Horny => "creature.horny",
    }
}

/// The pack name of a hero.
fn hero_key(kind: HeroKind) -> &'static str {
    match kind {
        HeroKind::Guard => "hero.guard",
        HeroKind::Thief => "hero.thief",
        HeroKind::Dwarf => "hero.dwarf",
        HeroKind::ElvenArcher => "hero.elven_archer",
        HeroKind::Knight => "hero.knight",
        HeroKind::Monk => "hero.monk",
        HeroKind::Wizard => "hero.wizard",
        HeroKind::Fairy => "hero.fairy",
        HeroKind::Giant => "hero.giant",
        HeroKind::BlackKnight => "hero.black_knight_hero",
        HeroKind::Firefly => "hero.firefly",
        HeroKind::Rogue => "hero.rogue",
        HeroKind::Chicken => "hero.chicken",
    }
}

/// Original DK2 panel art, decoded from the player's own `EngineTextures.WAD`.
#[derive(Clone, Debug)]
struct UiArt {
    creatures: Vec<Option<Art>>,
    rooms: Vec<Option<Art>>,
    traps: Vec<Option<Art>>,
    doors: Vec<Option<Art>>,
    /// `MapRock.png`, the engine's stone surface, cropped to a seamless centre.
    rock: Option<Art>,
    /// `Map-BG.PNG`, the engine's earth surface.
    ground: Option<Art>,
    /// The shipped portal arch and hero gate tile meshes, drawn over their
    /// tiles instead of flat shapes.
    portal: Option<StaticArt>,
    hero_gate: Option<StaticArt>,
    /// The shipped furniture model for each [`RoomKind::ALL`] entry, in that
    /// order. Bridges have none.
    furniture: Vec<Option<StaticArt>>,
    /// The shipped model for each [`TrapKind::ALL`] entry, in that order.
    trap_meshes: Vec<Option<PropArt>>,
    /// The closed door model for each [`DoorKind::ALL_ROWS`] entry, in that
    /// order, named by the row's own `Doors.kwd` record.
    door_meshes: Vec<Option<MeshArt>>,
    /// `Torch1.kmf`, the wall torch the engine hangs on lit rock.
    torch: Option<PropArt>,
    /// `Gold Pile.kmf`, the heap a dropped or mined pile is drawn as.
    gold_pile: Option<PropArt>,
    /// `DHeart Arches.kmf`, the stone arch the heart chamber is built around.
    heart_arch: Option<StaticArt>,
    /// `DHeartPlug.kmf`, the round disc the heart stands on.
    heart_plug: Option<StaticArt>,
    /// Idle animations from `Meshes.WAD`, in [`CreatureKind::ALL`] order.
    meshes: Vec<Option<MeshArt>>,
    /// Idle animations from `Meshes.WAD`, in [`HeroKind::ALL`] order plus the
    /// chicken last.
    hero_meshes: Vec<Option<MeshArt>>,
    /// The original logo, from `Frontend.WAD`.
    logo: Option<Art>,
    /// The shipped title picture (`TitleScreen\Titlescreen.png`), the first
    /// screen the original opens on.
    title_screen: Option<Art>,
    /// Its big button frame, idle and under the Hand of Evil.
    big_button: Option<Art>,
    big_button_sel: Option<Art>,
    /// The framed level pictures from `Frontend.WAD`, keyed by the level code
    /// (`12`, `11a`, ...) taken from their `Level<c>-0.png` names.
    vignettes: Vec<(String, Art)>,
    /// The front end's stone floor, and the hall drawn over it.
    menu_floor: Option<Art>,
    backdrop: Option<Art>,
    /// The campaign map table, and each realm's marker placed on it.
    campaign_map: Option<Art>,
    markers: Vec<(u32, Art, Rect)>,
    /// The front-end typefaces the original draws with, from
    /// `Data/Text/Default/FONT_FRONTEND*.bf4`, and the in-game small one.
    font_heading: Option<Bf4>,
    font_label: Option<Bf4>,
    font_small: Option<Bf4>,
    /// The original Hand of Evil cursors from `Sprite.WAD`.
    cursor_idle: Option<Art>,
    cursor_gold: Option<Art>,
    cursor_thing: Option<Art>,
    cursor_pick: Option<Art>,
}

impl UiArt {
    fn load() -> Option<UiArt> {
        let bytes = find_wad("EngineTextures.WAD")?;
        let wad = freedkii_wad::Wad::parse(&bytes).ok()?;
        let creature_names: Vec<&str> = CreatureKind::ALL
            .iter()
            .map(|kind| match kind {
                CreatureKind::Imp => "imp.png",
                CreatureKind::Goblin => "goblin.png",
                CreatureKind::Skeleton => "skeleton.png",
                CreatureKind::Warlock => "warlock.png",
                CreatureKind::DarkElf => "dark_elf.png",
                CreatureKind::Mistress => "mistress.png",
                CreatureKind::Troll => "troll.png",
                CreatureKind::Salamander => "salamander.png",
                CreatureKind::Vampire => "vampire.png",
                CreatureKind::BileDemon => "bile_demon.png",
                CreatureKind::BlackKnight => "black_knight.png",
                CreatureKind::DarkAngel => "dark_angel.png",
                CreatureKind::Horny => "reaper.png",
            })
            .collect();
        let room_names: Vec<&str> = RoomKind::ALL
            .iter()
            .map(|room| match room {
                RoomKind::Treasury => "GUI\\Rooms\\Treasury.png",
                RoomKind::Lair => "lair.png",
                RoomKind::TrainingRoom => "training.png",
                RoomKind::Hatchery => "hatchery.png",
                RoomKind::Library => "dark_library.png",
                RoomKind::GuardRoom => "guard_room.png",
                RoomKind::Workshop => "GUI\\Rooms\\workshop.png",
                RoomKind::Casino => "casino.png",
                RoomKind::Temple => "temple.png",
                RoomKind::Prison => "prison.png",
                RoomKind::CombatPit => "pit.png",
                RoomKind::Graveyard => "graveyard.png",
                RoomKind::TortureChamber => "torture.png",
                RoomKind::WoodenBridge => "bridge.png",
                RoomKind::StoneBridge => "stone_bridge.png",
                RoomKind::DungeonHeart => "heart.png",
            })
            .collect();
        let trap_names: Vec<&str> = TrapKind::ALL
            .iter()
            .map(|trap| match trap {
                TrapKind::Spike => "spike.png",
                TrapKind::Lightning => "lightning.png",
                TrapKind::Gas => "gas.png",
                TrapKind::Fireburst => "fireburst.png",
                TrapKind::Boulder => "boulder.png",
                TrapKind::Alarm => "alarm.png",
                TrapKind::Sentry => "sentry.png",
                TrapKind::Freeze => "freeze.png",
                TrapKind::Fear => "fear.png",
                TrapKind::Trigger => "trigger.png",
                TrapKind::GuardPost => "Guard_Post.png",
            })
            .collect();
        let door_names: Vec<&str> = DoorKind::ALL
            .iter()
            .map(|door| match door {
                DoorKind::Wooden => "GUI\\Doors\\wood_door.png",
                DoorKind::Steel => "steel_door.png",
                DoorKind::Braced => "braced.png",
                DoorKind::Magic => "magic_door.png",
                DoorKind::Secret => "secret_door.png",
                DoorKind::Barricade => "barricade.png",
                DoorKind::HeroBarricade => "barricade.png",
                DoorKind::HeroPortcullis => "steel_door.png",
            })
            .collect();
        let rock = wad
            .find("MapRock.png")
            .and_then(|index| wad.data(index).ok())
            .and_then(Art::decode)
            .map(|art| art.cropped(24));
        let ground = wad
            .find("Map-BG.PNG")
            .and_then(|index| wad.data(index).ok())
            .and_then(Art::decode);
        let meshes = load_meshes();
        let tile_art_bytes = find_wad("Meshes.WAD");
        let tile_art = tile_art_bytes
            .as_ref()
            .and_then(|bytes| freedkii_wad::Wad::parse(bytes).ok());
        let portal = tile_art
            .as_ref()
            .and_then(|wad| StaticArt::load(wad, "PORTAL0.kmf"));
        let hero_gate = tile_art
            .as_ref()
            .and_then(|wad| StaticArt::load(wad, "3Tile_Hero_Gate0.kmf"));
        let furniture = RoomKind::ALL
            .iter()
            .map(|room| {
                let (name, _) = room_furniture(*room)?;
                tile_art
                    .as_ref()
                    .and_then(|wad| StaticArt::load(wad, name))
            })
            .collect();
        let trap_meshes = TrapKind::ALL
            .iter()
            .map(|kind| {
                tile_art
                    .as_ref()
                    .and_then(|wad| PropArt::load(wad, trap_mesh_name(*kind)))
            })
            .collect();
        let door_meshes = load_door_meshes(tile_art.as_ref());
        let torch = tile_art
            .as_ref()
            .and_then(|wad| PropArt::load(wad, "Torch1.kmf"));
        let gold_pile = tile_art
            .as_ref()
            .and_then(|wad| PropArt::load(wad, "Gold Pile.kmf"));
        let heart_arch = tile_art
            .as_ref()
            .and_then(|wad| StaticArt::load(wad, "DHeart Arches.kmf"));
        let heart_plug = tile_art
            .as_ref()
            .and_then(|wad| StaticArt::load(wad, "DHeartPlug.kmf"));
        let frontend_bytes = find_wad("Frontend.WAD");
        let frontend = frontend_bytes
            .as_ref()
            .and_then(|bytes| freedkii_wad::Wad::parse(bytes).ok());
        let logo = frontend.as_ref().and_then(|wad| {
            let index = wad.find("Logo.png")?;
            Art::decode(wad.data(index).ok()?)
        });
        let frontend_art = |name: &str| -> Option<Art> {
            let wad = frontend.as_ref()?;
            let index = find_ci(wad, name)?;
            Art::decode(wad.data(index).ok()?)
        };
        let title_screen = frontend_art("TitleScreen\\Titlescreen.png")
            .or_else(|| frontend_art("Titlescreen.png"));
        let big_button = frontend_art("Bigbutton.PNG");
        let big_button_sel = frontend_art("BigBtonSel.PNG");
        let sprite_bytes = find_wad("Sprite.WAD");
        let menu_floor = frontend.as_ref().and_then(|wad| {
            let index = wad.find("2dbackground.png")?;
            Art::decode(wad.data(index).ok()?)
        });
        let backdrop = frontend.as_ref().and_then(|wad| {
            let index = wad.find("BackdropMain.png")?;
            Art::decode(wad.data(index).ok()?)
        });
        let campaign_map = frontend.as_ref().and_then(|wad| {
            let index = find_ci(wad, "BackdropMap.png")?;
            Art::decode(wad.data(index).ok()?)
        });
        let markers = frontend
            .as_ref()
            .map(load_markers)
            .unwrap_or_default();
        // The port's own face supplies every printable ASCII glyph, so the
        // interface never needs the retail typefaces; the shipped font is
        // only laid underneath for anything outside ASCII, such as an accent.
        let load_font = |name: &str| -> Option<Bf4> {
            let path = find_data(&format!("Text/Default/{name}"))?;
            Bf4::parse(&std::fs::read(path).ok()?).ok()
        };
        let own_face = |scale: u8, name: &str| -> Option<Bf4> {
            let face = font_face::face(scale);
            Some(match load_font(name) {
                Some(retail) => retail.overlaid_with(&face),
                None => face,
            })
        };
        let font_heading = own_face(3, "FONT_FRONTEND28.bf4");
        let font_label = own_face(2, "FONT_FRONTEND20.bf4");
        let font_small = own_face(1, "FONT_INGAME12.bf4");
        let sprites = sprite_bytes
            .as_ref()
            .and_then(|bytes| freedkii_wad::Wad::parse(bytes).ok());
        let cursor = |name: &str| {
            let wad = sprites.as_ref()?;
            let index = wad.find(name)?;
            Art::decode(wad.data(index).ok()?)
        };
        let vignettes = frontend
            .as_ref()
            .map(load_vignettes)
            .unwrap_or_default();
        Some(UiArt {
            creatures: load_icons(&wad, &creature_names),
            rooms: load_icons(&wad, &room_names),
            traps: load_icons(&wad, &trap_names),
            doors: load_icons(&wad, &door_names),
            rock,
            ground,
            portal,
            hero_gate,
            furniture,
            trap_meshes,
            door_meshes,
            torch,
            gold_pile,
            heart_arch,
            heart_plug,
            meshes: meshes.0,
            hero_meshes: meshes.1,
            logo,
            title_screen,
            big_button,
            big_button_sel,
            vignettes,
            menu_floor,
            backdrop,
            campaign_map,
            markers,
            font_heading,
            font_label,
            font_small,
            cursor_idle: cursor("Idle.png"),
            cursor_gold: cursor("HoldGold.png"),
            cursor_thing: cursor("HoldThing.png"),
            cursor_pick: cursor("PickAxeHold.png"),
        })
    }

    /// The framed picture the frontend ships for a level code (`12`, `11a`),
    /// falling back to the first part of a level split over several maps.
    fn vignette(&self, key: &str) -> Option<&Art> {
        if let Some(art) = self.vignette_exact(key) {
            return Some(art);
        }
        self.vignette_exact(&format!("{key}a"))
    }

    fn vignette_exact(&self, key: &str) -> Option<&Art> {
        self.vignettes
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, art)| art)
    }

    /// The shipped furniture model for a room, when its mesh loaded.
    fn furniture(&self, room: RoomKind) -> Option<&StaticArt> {
        let index = RoomKind::ALL.iter().position(|entry| *entry == room)?;
        self.furniture.get(index)?.as_ref()
    }

    /// The closed model for a door, when its row's mesh loaded.
    fn door_mesh(&self, kind: DoorKind) -> Option<&MeshArt> {
        self.door_meshes
            .get(kind.kwd_index() as usize - 1)?
            .as_ref()
    }

    /// The shipped model for a trap, when it loaded.
    fn trap_mesh(&self, kind: TrapKind) -> Option<&PropArt> {
        let index = TrapKind::ALL.iter().position(|entry| *entry == kind)?;
        self.trap_meshes.get(index)?.as_ref()
    }

    fn icon(&self, mode: Mode, index: usize) -> Option<&Art> {
        match mode {
            Mode::Creatures => self.creatures.get(index)?.as_ref(),
            Mode::Rooms => self.rooms.get(index)?.as_ref(),
            Mode::Workshop => {
                if index < self.traps.len() {
                    self.traps.get(index)?.as_ref()
                } else {
                    self.doors.get(index - self.traps.len())?.as_ref()
                }
            }
            _ => None,
        }
    }

    /// Take the front end from the generated pack.
    ///
    /// Only what the pack carries is replaced: a partial pack leaves the rest
    /// of the retail front end in place, so the menu still works.
    fn apply_pack(&mut self, pack: &ArtPack) {
        let place = |key: &str, target: &mut Option<Art>| {
            if let Some(art) = pack.sprite(key) {
                *target = Some(art.clone());
            }
        };
        place("front.logo", &mut self.logo);
        place("front.title", &mut self.title_screen);
        place("front.backdrop", &mut self.backdrop);
        place("front.menu_floor", &mut self.menu_floor);
        place("front.campaign_map", &mut self.campaign_map);
        place("front.button", &mut self.big_button);
        place("front.button_selected", &mut self.big_button_sel);
        for level in 1..=20u32 {
            let key = format!("front.vignette_{level}");
            let Some(art) = pack.sprite(&key).cloned() else {
                continue;
            };
            let name = level.to_string();
            match self
                .vignettes
                .iter_mut()
                .find(|(existing, _)| *existing == name)
            {
                Some(entry) => entry.1 = art,
                None => self.vignettes.push((name, art)),
            }
        }
    }
}

/// Idle animation for each [`CreatureKind`], by the name the install ships.
///
/// Every entry was checked against `Meshes.WAD`: the names are the retail
/// creature's own animation files (`Imp_Idle1.kmf`, `Goblin-Idle1.kmf`, ...).
/// The Reaper has no `Idle` cycle, so its walk is used as the standing pose.
const CREATURE_MESHES: [&str; 13] = [
    "Imp_Idle1.kmf",
    "Goblin-Idle1.kmf",
    "Skeleton-idle1.kmf",
    "Warlock-Idle1.kmf",
    "DarkElf-Idle1.kmf",
    "Mis-Idle1.kmf",
    "Troll-Idle1.kmf",
    "Salamander-Idle1.kmf",
    "Vampire-Idle1.kmf",
    "BileDemon-Idle1.kmf",
    "DRKnight-Idle1.kmf",
    "DarkAngel-Idle2.kmf",
    "REA3_Walk.kmf",
];

/// One creature's retail animation, ready to pose.
#[derive(Clone, Debug)]
struct MeshArt {
    anim: freedkii_wad::kmf::Anim,
    /// The highest-detail triangles of each group.
    triangles: Vec<Vec<[u8; 3]>>,
    /// Model-space bounds over the animation.
    min: [f64; 3],
    max: [f64; 3],
}

impl MeshArt {
    fn load(wad: &freedkii_wad::Wad<'_>, name: &str) -> Option<MeshArt> {
        let index = find_mesh(wad, name)?;
        let raw = wad.data(index).ok()?;
        let data = freedkii_wad::kmf::decompress(raw).ok()?;
        let kmf = freedkii_wad::kmf::parse(&data).ok()?;
        let anim = kmf.anim?;
        if anim.frames == 0 || anim.groups.is_empty() {
            return None;
        }
        let triangles = anim
            .groups
            .iter()
            .map(|group| {
                let faces = group
                    .lod_faces
                    .first()
                    .copied()
                    .unwrap_or(group.triangles.len());
                group.triangles[..faces.min(group.triangles.len())].to_vec()
            })
            .collect();

        let mut min = [f64::MAX; 3];
        let mut max = [f64::MIN; 3];
        for frame in [0, anim.frames / 2, anim.frames - 1] {
            for group in &anim.groups {
                for vertex in &group.vertices {
                    let Some(position) = anim.vertex_position(vertex.itab_index, frame) else {
                        continue;
                    };
                    for axis in 0..3 {
                        min[axis] = min[axis].min(position[axis] as f64);
                        max[axis] = max[axis].max(position[axis] as f64);
                    }
                }
            }
        }
        if min[2] == f64::MAX {
            return None;
        }
        Some(MeshArt {
            anim,
            triangles,
            min,
            max,
        })
    }
}

/// A shipped static mesh, baked to world-space triangles for the tile art.
///
/// The portal and the hero gate are `Kind::Mesh` models: their groups index a
/// shared geometry table, which is placed by the model's own position and
/// scale. Creature meshes are animated instead, so they use [`MeshArt`].
#[derive(Clone, Debug)]
struct StaticArt {
    triangles: Vec<([f64; 3], [f64; 3], [f64; 3])>,
    min: [f64; 3],
    max: [f64; 3],
}

impl StaticArt {
    fn load(wad: &freedkii_wad::Wad<'_>, name: &str) -> Option<StaticArt> {
        let index = wad.find(name).or_else(|| find_ci(wad, name))?;
        let raw = wad.data(index).ok()?;
        let data = freedkii_wad::kmf::decompress(raw).ok()?;
        let kmf = freedkii_wad::kmf::parse(&data).ok()?;
        let mesh = kmf.mesh?;
        let scale = mesh.scale as f64;
        let place = |p: [f32; 3]| -> [f64; 3] {
            [
                p[0] as f64 * scale + mesh.position[0] as f64,
                p[1] as f64 * scale + mesh.position[1] as f64,
                p[2] as f64 * scale + mesh.position[2] as f64,
            ]
        };
        let mut triangles = Vec::new();
        let mut min = [f64::MAX; 3];
        let mut max = [f64::MIN; 3];
        for group in &mesh.groups {
            let faces = group
                .lod_faces
                .first()
                .copied()
                .unwrap_or(group.triangles.len());
            for triangle in &group.triangles[..faces.min(group.triangles.len())] {
                let mut points = [[0.0f64; 3]; 3];
                for (slot, corner) in triangle.iter().enumerate() {
                    let vertex = group.vertices.get(*corner as usize)?;
                    let position = mesh.geometry.get(vertex.geometry_index as usize)?;
                    points[slot] = place(*position);
                    for axis in 0..3 {
                        min[axis] = min[axis].min(points[slot][axis]);
                        max[axis] = max[axis].max(points[slot][axis]);
                    }
                }
                triangles.push((points[0], points[1], points[2]));
            }
        }
        if triangles.is_empty() {
            return None;
        }
        Some(StaticArt {
            triangles,
            min,
            max,
        })
    }
}

/// A shipped model drawn in the world: either a baked static mesh or the
/// first frame of an animated one.
#[derive(Clone, Debug)]
enum PropArt {
    Static(StaticArt),
    Animated(MeshArt),
}

impl PropArt {
    fn load(wad: &freedkii_wad::Wad<'_>, name: &str) -> Option<PropArt> {
        if let Some(anim) = MeshArt::load(wad, name) {
            return Some(PropArt::Animated(anim));
        }
        StaticArt::load(wad, name).map(PropArt::Static)
    }

    fn draw_prop(
        &self,
        canvas: &mut Canvas,
        cx: i32,
        cy: i32,
        colour: [u8; 4],
        height_px: f64,
    ) {
        match self {
            PropArt::Static(art) => draw_static(canvas, art, cx, cy, colour, height_px),
            PropArt::Animated(art) => draw_mesh(canvas, art, cx, cy, colour, height_px, 0.0),
        }
    }
}

/// Draw a static mesh with the same isometric projection and flat shading the
/// creature meshes use, standing on the tile's bottom corner.
fn draw_static(
    canvas: &mut Canvas,
    art: &StaticArt,
    cx: i32,
    cy: i32,
    colour: [u8; 4],
    height_px: f64,
) {
    let span = (art.max[2] - art.min[2]).max(1e-3);
    let scale = height_px / span;
    let mid_x = (art.min[0] + art.max[0]) / 2.0;
    let mid_y = (art.min[1] + art.max[1]) / 2.0;
    let base_z = art.max[2];
    const LIGHT: [f64; 3] = [-0.30, -0.42, 0.86];
    let mut faces: Vec<(f64, [(i32, i32); 3], f64)> = Vec::with_capacity(art.triangles.len());
    for (a, b, c) in &art.triangles {
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let normal = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let length =
            (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        let light = if length > 1e-9 {
            ((normal[0] * LIGHT[0] + normal[1] * LIGHT[1] + normal[2] * LIGHT[2]) / length).abs()
        } else {
            0.0
        };
        let point = |p: &[f64; 3]| -> (i32, i32, f64) {
            let x = p[0] - mid_x;
            let y = p[1] - mid_y;
            let z = p[2] - base_z;
            (
                (cx as f64 + (x - y) * scale * 0.60).round() as i32,
                (cy as f64 + (x + y) * scale * 0.30 + z * scale).round() as i32,
                x + y,
            )
        };
        let (ax, ay, ad) = point(a);
        let (bx, by, bd) = point(b);
        let (qx, qy, qd) = point(c);
        faces.push(((ad + bd + qd) / 3.0, [(ax, ay), (bx, by), (qx, qy)], light));
    }
    faces.sort_by(|left, right| {
        left.0
            .partial_cmp(&right.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for (_, points, light) in faces {
        canvas.triangle(points, shade(colour, (light * 60.0) as i32 - 45));
    }
}

/// The shipped furniture model drawn on a room tile, with its height in tile
/// units.
///
/// Every name is a `Meshes.WAD` entry: the rooms' own chests, dummies, anvils,
/// books, weapon racks, hands, tombstones and corner pillars. Bridges lay flat,
/// so they draw no prop.
/// The shipped model drawn for a trap, by the name `Meshes.WAD` carries.
fn trap_mesh_name(kind: TrapKind) -> &'static str {
    match kind {
        TrapKind::Spike => "Trap_spikes(activated).kmf",
        TrapKind::Lightning => "TRAP_LIGHTNING.kmf",
        TrapKind::Gas => "TRAP_GAS.kmf",
        TrapKind::Fireburst => "TRAP_FIREBURST.kmf",
        TrapKind::Boulder => "TRAP_BOULDER(Rolling).kmf",
        TrapKind::Alarm => "Trap_Alarm.kmf",
        TrapKind::Sentry => "Trap_Sentry(Static).kmf",
        TrapKind::Freeze => "Trap_Freeze.kmf",
        TrapKind::Fear => "fear_trap(idle).kmf",
        TrapKind::Trigger => "Trap_Trigger(static).kmf",
        TrapKind::GuardPost => "guard_post.kmf",
    }
}

fn room_furniture(room: RoomKind) -> Option<(&'static str, f64)> {
    Some(match room {
        RoomKind::Treasury => ("Gold Chest2.kmf", 1.0),
        RoomKind::Lair => ("Lair_Pillar.kmf", 2.6),
        RoomKind::TrainingRoom => ("Training Dummy.kmf", 2.0),
        RoomKind::Hatchery => ("Hatchery Coup.kmf", 1.4),
        RoomKind::Library => ("Library Book2.kmf", 1.0),
        RoomKind::GuardRoom => ("Guard_Post_Weapons.kmf", 1.8),
        RoomKind::Workshop => ("WorkShop Anvil.kmf", 1.2),
        RoomKind::Casino => ("Casino_Pillar.kmf", 2.6),
        RoomKind::Temple => ("Temple_Hand.kmf", 1.8),
        RoomKind::Prison => ("Prison_Pillar.kmf", 2.6),
        RoomKind::CombatPit => ("Pit_Pillar.kmf", 2.6),
        RoomKind::Graveyard => ("TombStone1.kmf", 1.5),
        RoomKind::TortureChamber => ("Torture_Pendulum.kmf", 2.4),
        RoomKind::WoodenBridge
        | RoomKind::StoneBridge
        | RoomKind::DungeonHeart => return None,
    })
}

/// Idle animation for each [`HeroKind::ALL`] entry, plus the chicken last.
///
/// Archers ship no idle cycle, so their standing `Archer-Pray` pose is used;
/// the chicken's `Chicken-Idle` is a static mesh, so its walk cycle is used.
/// Firefly ships only a bed model, so the fairy's idle stands in for it.
const HERO_MESHES: [&str; 13] = [
    "Guard-Idle1.kmf",
    "Thief-Idle1.kmf",
    "Dwarf-Idle1.kmf",
    "Archer-Pray.kmf",
    "Knight-Idle1.kmf",
    "Monk-Idle1.kmf",
    "Wizard-Idle1.kmf",
    "Fai-Idle1.kmf",
    "Giant-Idle1.kmf",
    "DRKnight-Idle1.kmf",
    "Fai-Idle1.kmf",
    "Rogue-Idle1.kmf",
    "Chicken-Walk.kmf",
];

/// Every `Level<code>-0.png` in `Frontend.WAD`, keyed by its lowercased code.
fn load_vignettes(wad: &freedkii_wad::Wad<'_>) -> Vec<(String, Art)> {
    let mut out = Vec::new();
    for index in 0..wad.entries().len() {
        let Ok(name) = wad.name(index) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let Some(key) = lower
            .strip_prefix("level")
            .and_then(|rest| rest.strip_suffix("-0.png"))
        else {
            continue;
        };
        if let Some(art) = wad.data(index).ok().and_then(Art::decode) {
            out.push((key.to_string(), art));
        }
    }
    out
}

/// Load one realm from the install's maps, with its briefing lines.
fn load_retail(
    maps: Option<&Path>,
    level: u32,
    part: u8,
    seed: u64,
    difficulty: Difficulty,
) -> Option<(World, PathBuf, Vec<String>)> {
    let dir = maps?;
    let loaded = freedkii_level::load_part(dir, level, part).ok()?;
    let briefing = loaded
        .briefing
        .as_ref()
        .map(|briefing| briefing.strings.clone())
        .unwrap_or_default();
    let world = loaded.to_world(level, seed, difficulty).ok()?;
    Some((world, loaded.path, briefing))
}

/// Load one shipped map by name as its own game, with its briefing lines.
///
/// Unlike [`load_retail`], a named map is a skirmish or secret level: it runs
/// its own trigger tree and rival Keepers, and the campaign's wave clock and
/// Portal Gem do not apply (see `World::as_skirmish`).
fn load_map(
    maps: Option<&Path>,
    name: &str,
    seed: u64,
    difficulty: Difficulty,
) -> Option<(World, PathBuf, Vec<String>)> {
    let dir = maps?;
    let loaded = freedkii_level::load_named(dir, name).ok()?;
    let briefing = loaded
        .briefing
        .as_ref()
        .map(|briefing| briefing.strings.clone())
        .unwrap_or_default();
    let world = loaded.to_map_world(seed, difficulty).ok()?;
    Some((world, loaded.path, briefing))
}

/// Resolve a `Meshes.WAD` entry from a name as a rule table writes it.
///
/// `Doors.kwd` names its models `DoorA-Close` and `heroport_open`, while the
/// archive stores `DoorA-Close.kmf` and `HeroPort_Open.kmf`: the extension and
/// the case belong to the archive, not to the table.
fn find_mesh(wad: &freedkii_wad::Wad<'_>, name: &str) -> Option<usize> {
    if let Some(index) = wad.find(name) {
        return Some(index);
    }
    let mut candidates = vec![name.to_string(), format!("{name}.kmf")];
    for swapped in [name.replace('_', "-"), name.replace('-', "_")] {
        candidates.push(swapped.clone());
        candidates.push(format!("{swapped}.kmf"));
    }
    candidates
        .iter()
        .find_map(|candidate| find_ci(wad, candidate))
}

/// Case-insensitive entry lookup, because the install mixes both spellings.
fn find_ci(wad: &freedkii_wad::Wad<'_>, name: &str) -> Option<usize> {
    let want = name.to_ascii_lowercase();
    for index in 0..wad.entries().len() {
        if wad
            .name(index)
            .map(|have| have.eq_ignore_ascii_case(&want))
            .unwrap_or(false)
        {
            return Some(index);
        }
    }
    None
}

/// The campaign map's placement table, one `x/y` and `w/h` per level marker.
///
/// `2dFEcrop.txt` is the front end's own crop list: rows of
/// `2Dlevel12-1.png <x>,<y> <w>,<h>` in the front end's 640x480 space.
fn parse_crops(text: &str) -> Vec<(u32, i32, i32, i32, i32)> {
    let mut out: Vec<(u32, i32, i32, i32, i32)> = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let Some(rest) = lower.strip_prefix("2dlevel") else {
            continue;
        };
        let Some(code) = rest.strip_suffix("-1.png") else {
            continue;
        };
        // A realm split over several missions lists each part (`11a`, `11b`);
        // the first row of the realm places its marker.
        let digits = code.trim_end_matches(|character: char| character.is_ascii_alphabetic());
        let Ok(level) = digits.parse::<u32>() else {
            continue;
        };
        if out.iter().any(|(seen, ..)| *seen == level) {
            continue;
        }
        let (Some(at), Some(size)) = (parts.next(), parts.next()) else {
            continue;
        };
        let pair = |text: &str| -> Option<(i32, i32)> {
            let (x, y) = text.split_once(',')?;
            Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
        };
        let (Some((x, y)), Some((width, height))) = (pair(at), pair(size)) else {
            continue;
        };
        out.push((level, x, y, width, height));
    }
    out
}

/// The campaign map's markers: each realm's own painted shape, keyed to the
/// placement the front end's table gives it.
fn load_markers(wad: &freedkii_wad::Wad<'_>) -> Vec<(u32, Art, Rect)> {
    let Some(index) = find_ci(wad, "2dFEcrop.txt") else {
        return Vec::new();
    };
    let Ok(text) = wad.data(index).map(|bytes| String::from_utf8_lossy(bytes).into_owned()) else {
        return Vec::new();
    };
    // The table is authored in the front end's 640x480 space; this window is
    // 1280x720, so the 4:3 picture is drawn 720 high and 960 wide, centred.
    let scale = 1.5;
    let offset_x = 160.0;
    let mut out = Vec::new();
    for (level, x, y, width, height) in parse_crops(&text) {
        // Realms split over several missions only ship suffixed shapes, so
        // the first part's picture stands in for the realm at large.
        let marker = ["", "a", "b", "c"]
            .iter()
            .find_map(|suffix| find_ci(wad, &format!("2dlevel{level}{suffix}-1.png")));
        let Some(marker) = marker else {
            continue;
        };
        let Some(mut art) = wad.data(marker).ok().and_then(Art::decode) else {
            continue;
        };
        // The markers are keyed magenta rather than alpha-blended.
        for pixel in art.pixels.iter_mut() {
            if pixel[0] > 200 && pixel[2] > 200 && pixel[1] < 80 {
                pixel[3] = 0;
            }
        }
        let rect = Rect::new(
            (offset_x + x as f64 * scale).round() as i32,
            (y as f64 * scale).round() as i32,
            (width as f64 * scale).round() as i32,
            (height as f64 * scale).round() as i32,
        );
        out.push((level, art, rect));
    }
    out.sort_by_key(|(level, _, _)| *level);
    out
}

fn load_meshes() -> (Vec<Option<MeshArt>>, Vec<Option<MeshArt>>) {
    let empty = || {
        (
            vec![None; CREATURE_MESHES.len()],
            vec![None; HERO_MESHES.len()],
        )
    };
    let Some(bytes) = find_wad("Meshes.WAD") else {
        return empty();
    };
    let Ok(wad) = freedkii_wad::Wad::parse(&bytes) else {
        return empty();
    };
    let load = |names: &[&str]| names.iter().map(|name| MeshArt::load(&wad, name)).collect();
    (load(&CREATURE_MESHES), load(&HERO_MESHES))
}

/// Load the closed models named by the shipped `Doors.kwd` rows.
///
/// The table is the authority: row 0 (Wooden) names `DoorA-Close`, row 1
/// (Steel) `DoorD-Close`, row 2 (Braced) `DoorB-Close`, row 3 (Magic)
/// `DoorC-Close`, row 4 (Secret) `DoorF-Close` and row 7 (Hero Portcullis)
/// `heroport_close`. Both barricade rows name no model, so their slot stays
/// empty and the procedural fence is drawn.
fn load_door_meshes(wad: Option<&freedkii_wad::Wad<'_>>) -> Vec<Option<MeshArt>> {
    let mut out = vec![None; DoorKind::ALL_ROWS.len()];
    let Some(wad) = wad else {
        return out;
    };
    let Some(bytes) = find_data("editor/Doors.kwd").and_then(|path| fs::read(path).ok()) else {
        return out;
    };
    let Ok(table) = freedkii_kwd::Table::parse(&bytes) else {
        return out;
    };
    for (row, slot) in out.iter_mut().enumerate() {
        if let Some((_, close)) = table.door_meshes(row) {
            *slot = MeshArt::load(wad, close);
        }
    }
    out
}

fn load_icons(wad: &freedkii_wad::Wad<'_>, names: &[&str]) -> Vec<Option<Art>> {
    names
        .iter()
        .map(|name| {
            wad.find(name)
                .and_then(|index| wad.data(index).ok())
                .and_then(Art::decode)
        })
        .collect()
}

/// Find a retail file under the install's `Data` directory, searching next to
/// the executable, the working directory, or `FREEDKII_DATA`.
fn find_data(file: &str) -> Option<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(dir) = std::env::var("FREEDKII_DATA") {
        roots.push(PathBuf::from(dir));
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd.clone());
        if let Some(parent) = cwd.parent() {
            roots.push(parent.to_path_buf());
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut at = exe.parent();
        for _ in 0..5 {
            let Some(dir) = at else { break };
            roots.push(dir.to_path_buf());
            at = dir.parent();
        }
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    for root in roots {
        for relative in [
            format!("Data/{file}"),
            format!("../Data/{file}"),
            file.to_string(),
        ] {
            let path = root.join(relative);
            if seen.contains(&path) {
                continue;
            }
            seen.push(path.clone());
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// Read a retail file from the install's `Data` directory.
fn find_wad(file: &str) -> Option<Vec<u8>> {
    find_data(file).and_then(|path| fs::read(path).ok())
}

/// Load `EnginePath<id>.KCS` from `Paths.WAD`.
fn load_camera_path(id: u8) -> Option<freedkii_wad::kcs::CameraPath> {
    let bytes = find_wad("Paths.WAD")?;
    let wad = freedkii_wad::Wad::parse(&bytes).ok()?;
    let wanted = format!("EnginePath{id}.KCS");
    let index = (0..wad.entries().len()).find(|&index| {
        wad.name(index)
            .map(|name| name.eq_ignore_ascii_case(&wanted))
            .unwrap_or(false)
    })?;
    freedkii_wad::kcs::CameraPath::parse(wad.data(index).ok()?).ok()
}

/// The army count as the status strip shows it: `12/15` when the portals set
/// a ceiling, plain `12` before a portal is claimed and there is none.
fn army_line(world: &freedkii_core::World) -> String {
    army_label(world.army_size(), world.portal_allowance())
}

fn army_label(army: usize, allowance: usize) -> String {
    if allowance == 0 {
        army.to_string()
    } else {
        format!("{army}/{allowance}")
    }
}

/// Fit a line to a pixel width using the same face that will draw it.
fn fit_width(font: Option<&Bf4>, text: &str, max_px: i32) -> String {
    let Some(font) = font else {
        return fit(text, (max_px / 8).max(1) as usize);
    };
    if font.measure(text, 1) <= max_px {
        return text.to_string();
    }
    let mut out = String::new();
    for character in text.chars() {
        let mut candidate = out.clone();
        candidate.push(character);
        if font.measure(&format!("{candidate}.."), 1) > max_px {
            break;
        }
        out = candidate;
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out.push_str("..");
    out
}

fn fit(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(2)).collect();
    out.push_str("..");
    out
}

/// Split a palette name over two lines when one line would truncate it.
///
/// A 52-pixel slot fits about eight characters, so a spaced name such as
/// `BLACK KNIGHT` becomes `BLACK` / `KNIGHT` and keeps every letter. A single
/// long word has no break to take and stays on one fitted line.
fn palette_lines(name: &str) -> Vec<String> {
    if name.chars().count() <= 8 {
        return vec![name.to_string()];
    }
    let words: Vec<&str> = name.split_whitespace().collect();
    if words.len() >= 2 {
        let mut best: Option<(usize, Vec<String>)> = None;
        for split in 1..words.len() {
            let left = words[..split].join(" ");
            let right = words[split..].join(" ");
            let width = left.chars().count().max(right.chars().count());
            let lines = vec![fit(&left, 8), fit(&right, 8)];
            if best.as_ref().map(|(known, _)| width < *known).unwrap_or(true) {
                best = Some((width, lines));
            }
        }
        if let Some((_, lines)) = best {
            return lines;
        }
    }
    vec![fit(name, 7)]
}

/// Break `text` into lines of at most `width` characters on spaces.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if line.is_empty() {
            line.push_str(word);
        } else if line.chars().count() + 1 + word.chars().count() <= width {
            line.push(' ');
            line.push_str(word);
        } else {
            lines.push(std::mem::take(&mut line));
            line.push_str(word);
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn gold_or_dim(has_art: bool) -> [u8; 4] {
    if has_art {
        GOLD
    } else {
        DIM
    }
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

/// Map four world-space corners (tile x, tile y, height) to texture
/// coordinates. The same linear map is used by every face, so the stone grain
/// continues from a tile's top onto its side.
fn face_uv(points: [(f64, f64, f64); 4], scale: f64) -> [(f64, f64); 4] {
    points.map(|(x, y, z)| (x * scale, (y - z) * scale))
}

fn base_colour(tile: Tile) -> [u8; 4] {
    match tile {
        Tile::Rock => [74, 61, 50, 255],
        Tile::Dirt => [103, 78, 50, 255],
        Tile::Water => [30, 66, 110, 255],
        Tile::Lava => [172, 62, 24, 255],
        Tile::WoodenBridge => [128, 92, 52, 255],
        Tile::StoneBridge => [128, 126, 132, 255],
        Tile::Floor => [118, 100, 76, 255],
        Tile::Gold => [139, 103, 45, 255],
        Tile::Gems => [40, 84, 96, 255],
        Tile::Heart => [96, 34, 30, 255],
        Tile::HeroGate => [66, 44, 84, 255],
        Tile::Portal => [112, 54, 106, 255],
        Tile::ClaimedPortal => [54, 108, 96, 255],
        Tile::Door => [92, 68, 46, 255],
        _ => tile
            .room()
            .map(|room| shade(room_colour(room), 8))
            .unwrap_or([100, 84, 64, 255]),
    }
}

// ---------------------------------------------------------------------------
// Geometry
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
///
/// The four visible tabs mirror the original's bottom panel. Digging and
/// selling remain instantaneous tools (key `6` and key `5`, or right-click
/// for selling) rather than taking up panel space.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Send imps to dig or mine.
    Dig,
    /// Summon the selected creature.
    Creatures,
    /// Build the selected room.
    Rooms,
    /// Cast the selected spell.
    Spells,
    /// Place the selected trap or door.
    Workshop,
    /// Sell the tile under the cursor.
    Sell,
}

impl Mode {
    const TABS: [Mode; 4] = [Mode::Creatures, Mode::Rooms, Mode::Spells, Mode::Workshop];

    fn name(self) -> &'static str {
        match self {
            Mode::Dig => "DIG",
            Mode::Creatures => "CREATURES",
            Mode::Rooms => "ROOMS",
            Mode::Spells => "SPELLS",
            Mode::Workshop => "WORKSHOP",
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

/// A raised stone-and-brass plaque: the interface's standard plate.
fn draw_plaque(canvas: &mut Canvas, rect: Rect, lit: bool) {
    let (top, bottom) = if lit {
        ([86, 66, 42, 255], [58, 43, 28, 255])
    } else {
        ([54, 44, 35, 255], [33, 26, 21, 255])
    };
    canvas.rect(rect.x + 1, rect.y + 1, rect.w, rect.h, [8, 6, 5, 255]);
    canvas.vgrad(rect.x, rect.y, rect.w, rect.h, top, bottom);
    // A crack of light along the top and left, shadow along the bottom.
    canvas.rect(rect.x, rect.y, rect.w, 1, if lit { GOLD } else { [94, 76, 58, 255] });
    canvas.rect(rect.x, rect.y, 1, rect.h, if lit { [122, 98, 62, 255] } else { [74, 60, 46, 255] });
    canvas.rect(rect.x, rect.y + rect.h - 1, rect.w, 1, [16, 12, 10, 255]);
    canvas.rect(rect.x + rect.w - 1, rect.y, 1, rect.h, [20, 15, 12, 255]);
    canvas.rect(rect.x + 1, rect.y + 1, rect.w - 2, 1, [110, 88, 62, 255]);
    canvas.frame_rect(rect.x + 2, rect.y + 2, rect.w - 4, rect.h - 4, 1, [30, 23, 18, 255]);
    for (dx, dy) in [(4, 4), (rect.w - 5, 4), (4, rect.h - 5), (rect.w - 5, rect.h - 5)] {
        draw_rivet(canvas, rect.x + dx, rect.y + dy);
    }
}

/// A brass rivet with a dark seat and a single specular dot.
fn draw_rivet(canvas: &mut Canvas, x: i32, y: i32) {
    canvas.rect(x - 1, y - 1, 3, 3, [34, 26, 19, 255]);
    canvas.put(x, y, [150, 120, 74, 255]);
    canvas.put(x, y - 1, [206, 172, 108, 255]);
}

/// A sunken recess for a palette slot or a readout cell.
fn draw_recess(canvas: &mut Canvas, rect: Rect, tone: [u8; 4]) {
    canvas.rect(rect.x, rect.y, rect.w, rect.h, [12, 9, 7, 255]);
    canvas.vgrad(
        rect.x + 1,
        rect.y + 1,
        rect.w - 2,
        rect.h - 2,
        [18, 14, 11, 255],
        tone,
    );
    canvas.rect(rect.x, rect.y, rect.w, 1, [8, 6, 5, 255]);
    canvas.rect(rect.x, rect.y, 1, rect.h, [8, 6, 5, 255]);
    canvas.rect(rect.x + 1, rect.y + rect.h - 1, rect.w - 1, 1, [78, 62, 46, 255]);
    canvas.rect(rect.x + rect.w - 1, rect.y + 1, 1, rect.h - 1, [58, 46, 34, 255]);
}

fn mode_rect(index: usize) -> Rect {
    Rect::new(210 + index as i32 * 92, 596, 88, 38)
}

fn palette_rect(index: usize) -> Rect {
    Rect::new(210 + index as i32 * 56, 644, 52, 60)
}

fn pause_rect() -> Rect {
    Rect::new(950, 674, 64, 30)
}

fn speed_rect() -> Rect {
    Rect::new(1020, 674, 50, 30)
}

fn save_rect() -> Rect {
    Rect::new(1076, 674, 48, 30)
}

fn load_rect() -> Rect {
    Rect::new(1130, 674, 48, 30)
}

fn restart_rect() -> Rect {
    Rect::new(1184, 674, 84, 30)
}

/// The temple panel's frame, sized to its recipe list.
fn temple_panel_rect(lines: usize) -> Rect {
    let height = 152 + lines as i32 * 18;
    Rect::new((LOGICAL_W - 700) / 2, (LOGICAL_H - height) / 2, 700, height)
}

fn temple_close_rect(lines: usize) -> Rect {
    let panel = temple_panel_rect(lines);
    Rect::new(panel.x + panel.w / 2 - 60, panel.y + panel.h - 42, 120, 28)
}

/// The temple's playable recipes, one line each: the ingredients as a
/// multiset in table order, then the reward. Recipes this port cannot pay —
/// the hero ingredients and the specials outside [`freedkii_core::TempleReward`]
/// — are left out, because the temple never accepts them.
fn temple_recipe_lines(world: &World) -> Vec<String> {
    let mut lines = Vec::new();
    for recipe in &world.sacrifices {
        if !recipe.is_playable() {
            continue;
        }
        let reward = match (recipe.reward_creature(), recipe.reward_object()) {
            (Some(creature), _) => creature.name().to_ascii_uppercase(),
            (_, Some(object)) => object.name().to_ascii_uppercase(),
            _ => continue,
        };
        let mut ingredients: Vec<(String, usize)> = Vec::new();
        for item in recipe.items.iter().filter(|item| !item.is_empty()) {
            let name = item
                .creature_kind()
                .map(|kind| kind.name().to_ascii_uppercase())
                .unwrap_or_else(|| format!("CREATURE #{}", item.id));
            match ingredients.iter_mut().find(|(known, _)| *known == name) {
                Some((_, count)) => *count += 1,
                None => ingredients.push((name, 1)),
            }
        }
        let list = ingredients
            .iter()
            .map(|(name, count)| format!("{count} x {name}"))
            .collect::<Vec<_>>()
            .join(" + ");
        lines.push(format!("{list}  ->  {reward}"));
    }
    lines
}

/// The toast line for a temple offering.
fn sacrifice_message(outcome: SacrificeOutcome) -> String {
    match outcome {
        SacrificeOutcome::Granted { creature } => format!(
            "The temple accepts the sacrifice and grants a {}.",
            creature.name()
        ),
        SacrificeOutcome::GrantedSpecial { object } => format!(
            "The temple accepts the sacrifice: {} - {}.",
            object.name(),
            object.description()
        ),
        SacrificeOutcome::Waiting { offered } => format!(
            "The temple holds the offering. {offered} creature{} wait.",
            if offered == 1 { "" } else { "s" }
        ),
        SacrificeOutcome::Refused => "The temple has no use for that offering.".to_string(),
    }
}

fn minimap_centre() -> (i32, i32) {
    (92, 654)
}

fn minimap_rect() -> Rect {
    let (cx, cy) = minimap_centre();
    Rect::new(cx - 58, cy - 58, 116, 116)
}

fn next_button() -> Rect {
    Rect::new(380, 392, 220, 44)
}

fn restart_button(outcome: Outcome) -> Rect {
    match outcome {
        Outcome::Victory => Rect::new(680, 392, 220, 44),
        Outcome::Defeat => Rect::new(530, 392, 220, 44),
    }
}

// ---------------------------------------------------------------------------
// Front end
// ---------------------------------------------------------------------------

/// A front end page.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MenuPage {
    /// The shipped title picture, dismissed by any key or click.
    Title,
    /// The main menu.
    Main,
    /// The twenty realms, one picture each.
    Levels,
    /// The campaign map, with each realm placed by the front end's own table.
    Map,
    /// Every shipped map that is not a campaign realm, as a picker.
    Maps,
}

/// The front end, while it is on screen.
#[derive(Clone, Debug)]
struct Menu {
    page: MenuPage,
    /// The names the map page offers, in the order it draws them.
    maps: Vec<String>,
}

/// Numbered save slots the in-game SAVE and LOAD buttons offer.
const SAVE_SLOTS: usize = 6;

/// The in-game save/load window, while it is open.
#[derive(Clone, Debug)]
struct SlotMenu {
    /// Whether a click writes a slot (`true`) or reads one (`false`).
    saving: bool,
    /// What each slot held when the window opened, one entry per slot.
    summaries: [Option<String>; SAVE_SLOTS],
    /// The last refusal, shown in the window because no other toast is
    /// visible over the front end.
    note: Option<String>,
}

/// File backing one numbered slot. Slot zero is `freedkii-save1.txt`; the
/// quicksave keeps its own `freedkii-quicksave.txt`.
fn slot_file(slot: usize) -> String {
    format!("freedkii-save{}.txt", slot + 1)
}

/// A slot's realm and tick, read from the save's own header lines.
fn slot_summary(slot: usize) -> Option<String> {
    let text = fs::read_to_string(slot_file(slot)).ok()?;
    let mut lines = text.lines();
    if !lines.next()?.starts_with("freedkii-save ") {
        return None;
    }
    let mut realm = None;
    let mut tick = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("level ") {
            realm = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = line.strip_prefix("tick ") {
            tick = rest.trim().parse::<u64>().ok();
        }
        if realm.is_some() && tick.is_some() {
            break;
        }
    }
    Some(match (realm, tick) {
        (Some(level), Some(tick)) => format!("REALM {}  TICK {tick}", level + 1),
        (Some(level), None) => format!("REALM {}", level + 1),
        _ => "SAVED GAME".to_string(),
    })
}

fn slot_panel() -> Rect {
    Rect::new((LOGICAL_W - 640) / 2, 130, 640, 470)
}

fn slot_row(slot: usize) -> Rect {
    let panel = slot_panel();
    Rect::new(panel.x + 24, panel.y + 86 + slot as i32 * 48, panel.w - 48, 42)
}

fn slot_cancel() -> Rect {
    let panel = slot_panel();
    Rect::new(panel.x + panel.w - 150, panel.y + panel.h - 54, 126, 34)
}

const MENU_ITEMS: [&str; 9] = [
    "NEW CAMPAIGN",
    "LOAD GAME",
    "LEVEL SELECT",
    "CAMPAIGN MAP",
    "SKIRMISH MAPS",
    "SOUND",
    "MOVIES",
    "DIFFICULTY",
    "QUIT",
];

/// The text on one main-menu button.
///
/// The three settings sit at indices 5, 6 and 7, after the five pages, so
/// their labels have to track the same indices the press handler acts on.
fn menu_label(index: usize, sound: bool, movies: bool, difficulty: Difficulty) -> String {
    match index {
        5 => format!("SOUND: {}", if sound { "ON" } else { "OFF" }),
        6 => format!("FILMS: {}", if movies { "ON" } else { "OFF" }),
        7 => format!("DIFFICULTY: {}", difficulty.name().to_uppercase()),
        _ => MENU_ITEMS.get(index).copied().unwrap_or_default().to_string(),
    }
}

fn menu_button(index: usize) -> Rect {
    // Shaped to the front end's own `Bigbutton.PNG` frame, 298x58. Nine
    // buttons start higher than the old eight so the last still fits.
    Rect::new(64, 210 + index as i32 * 56, 332, 56)
}

fn menu_back() -> Rect {
    Rect::new(30, 20, 130, 40)
}

fn menu_cell(level: u32) -> Rect {
    let column = (level % 5) as i32;
    let row = (level / 5) as i32;
    Rect::new(90 + column * 212, 186 + row * 118, 200, 104)
}

/// Four columns fit the thirty-one shipped non-campaign maps on one page.
const MAP_COLUMNS: usize = 4;

fn map_cell(index: usize) -> Rect {
    let column = (index % MAP_COLUMNS) as i32;
    let row = (index / MAP_COLUMNS) as i32;
    Rect::new(40 + column * 300, 190 + row * 56, 292, 48)
}

// ---------------------------------------------------------------------------
// Game state
// ---------------------------------------------------------------------------

/// What the Hand of Evil is holding.
#[derive(Clone, Debug)]
enum Carried {
    /// A creature picked up from the dungeon.
    Creature(Creature),
    /// A captured hero lifted out of its prison.
    Prisoner(Prisoner),
    /// A loose gold pile the Hand lifted, worth this many coins.
    Gold(u32),
}

/// One GUI session: world, camera, interaction state and frame timing.
pub struct Game {
    /// The simulation.
    pub world: World,
    /// Current interaction mode.
    pub mode: Mode,
    room_index: usize,
    creature_index: usize,
    spell_index: usize,
    workshop_index: usize,
    art: Option<UiArt>,
    /// Original art generated for the port, preferred over retail art.
    pack: Option<ArtPack>,
    paused: bool,
    speed_index: usize,
    sound: bool,
    hover: Option<(i32, i32)>,
    drag: Option<(i32, i32)>,
    /// Whether the possessed group-select key is waiting for clicks.
    group_select: bool,
    possessed: Option<u32>,
    /// The possessed creature's selected spell row, or `None` for melee.
    possessed_spell: Option<usize>,
    /// Whether the possessed Bile Demon is aiming Dwarf Chucking.
    possessed_chuck: bool,
    carried: Option<Carried>,
    cam_x: f64,
    cam_y: f64,
    zoom: usize,
    /// Whether Insert's sniper view is on, and the zoom to restore.
    sniper_view: bool,
    zoom_before_sniper: usize,
    accumulator: f64,
    toast: Option<(String, Instant)>,
    /// The temple tile whose recipe panel is open, while it is open.
    temple_panel: Option<(i32, i32)>,
    last_cue: Option<Instant>,
    /// The retail map this level was loaded from, if any.
    pub original_map: Option<PathBuf>,
    /// The authored briefing lines shown before the level starts.
    briefing: Vec<String>,
    /// `Data/editor/maps`, so later levels, restarts and loads stay retail.
    maps: Option<PathBuf>,
    /// The line being spoken and when it stops being shown.
    subtitle: Option<(String, Instant)>,
    /// The Hand of Evil's position in logical pixels, while it is over the
    /// window.
    pointer: Option<(i32, i32)>,
    /// The cutscene on screen, while one is playing.
    cutscene: Option<Movie>,
    /// Films waiting behind it.
    cutscene_queue: VecDeque<PathBuf>,
    /// Whether the shipped films may be played at all.
    movies: bool,
    /// Whether the campaign-complete outro has already been queued.
    outro_queued: bool,
    /// The front end, while it is open.
    menu: Option<Menu>,
    /// The in-game save/load window, while it is open.
    slot_menu: Option<SlotMenu>,
    /// Whether the simulation was paused before the window opened.
    slot_pause_before: bool,
    /// Set by the menu's Quit button; the window loop reads it.
    quit_requested: bool,
    /// The `.KCS` camera path being followed, while one is playing.
    camera_flight: Option<CameraFlight>,
}

/// A scripted camera path in flight, sampled at the retail 30 keyframes/s.
struct CameraFlight {
    path: freedkii_wad::kcs::CameraPath,
    frame: usize,
    fraction: f32,
    /// Script action point the path coordinates are relative to, in tiles.
    anchor: (f64, f64),
}

impl Game {
    /// Start a level, on the original map when one is available.
    pub fn new(options: &GuiOptions) -> Game {
        let loaded = match options.map.as_deref() {
            Some(name) => load_map(
                options.maps.as_deref(),
                name,
                options.seed,
                options.difficulty,
            ),
            None => load_retail(
                options.maps.as_deref(),
                options.level,
                options.part,
                options.seed,
                options.difficulty,
            ),
        };
        let (mut world, original_map, briefing): (World, Option<PathBuf>, Vec<String>) =
            match loaded {
                Some((world, path, briefing)) => (world, Some(path), briefing),
                None => (
                    World::start_with(options.seed, options.level, options.difficulty),
                    None,
                    Vec::new(),
                ),
            };
        // The front end opens on the level briefing, so condition 72 waits
        // until the player dismisses it.
        world.script_state.transition_ended = false;
        let cam_x = world.heart_at.0 as f64;
        let cam_y = world.heart_at.1 as f64;
        let toast = original_map.as_ref().map(|path| {
            let name = if world.is_skirmish() {
                world.level_name()
            } else {
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("map")
            };
            (
                format!(
                    "Original map {name}: {}x{}.",
                    world.grid.width(),
                    world.grid.height()
                ),
                Instant::now(),
            )
        });
        let movies = options.movies && options.screenshot.is_none();
        // The generated pack carries the front end as well as the dungeon, so
        // it replaces the retail logo, key art, map, vignettes and panel icons
        // wherever it has them.  Whatever it lacks stays as it was.
        let pack = ArtPack::load();
        let mut art = UiArt::load();
        if let (Some(pack), Some(ui)) = (pack.as_ref(), art.as_mut()) {
            ui.apply_pack(pack);
        }
        let mut game = Game {
            world,
            mode: Mode::Creatures,
            room_index: 0,
            creature_index: 0,
            spell_index: 0,
            workshop_index: 0,
            art,
            pack,
            paused: false,
            speed_index: 0,
            sound: options.sound,
            hover: None,
            drag: None,
            group_select: false,
            possessed: None,
            possessed_spell: None,
            possessed_chuck: false,
            carried: None,
            cam_x,
            cam_y,
            zoom: 2,
            sniper_view: false,
            zoom_before_sniper: 2,
            accumulator: 0.0,
            toast,
            temple_panel: None,
            last_cue: None,
            original_map,
            briefing,
            maps: options.maps.clone(),
            subtitle: None,
            pointer: None,
            cutscene: None,
            cutscene_queue: VecDeque::new(),
            movies,
            outro_queued: false,
            menu: None,
            slot_menu: None,
            slot_pause_before: false,
            quit_requested: false,
            camera_flight: None,
        };
        if options.menu && options.map.is_none() {
            let page = if game.art.as_ref().and_then(|art| art.title_screen.as_ref()).is_some() {
                MenuPage::Title
            } else {
                MenuPage::Main
            };
            let maps = game.skirmish_maps();
            game.menu = Some(Menu { page, maps });
        }
        // The realm's own film runs before its briefing. The shipped brand
        // film is not played: `BullfrogIntro.tgq` is the EA logo followed by
        // the Bullfrog mark, neither of which belongs to the game.
        if game.movies && !options.menu && options.map.is_none() {
            // A named map is not a realm, so the campaign's films stay away.
            game.queue_cutscene(options.level);
            game.play_queued_movie();
        }
        game
    }

    /// Whether the front end is on screen.
    pub fn menu_active(&self) -> bool {
        self.menu.is_some()
    }

    /// Whether the menu's Quit button was pressed.
    pub fn quit_requested(&self) -> bool {
        self.quit_requested
    }

    /// Every shipped map that is not one of the campaign's twenty realms.
    ///
    /// That is the 19 Setup maps, `Secret5`, the four other secret levels,
    /// `Sec` and `mpd1`-`MPD6`: thirty-one maps in this install.
    fn skirmish_maps(&self) -> Vec<String> {
        let Some(dir) = self.maps.as_deref() else {
            return Vec::new();
        };
        freedkii_level::map_names(dir)
            .into_iter()
            .filter(|name| !name.to_ascii_lowercase().starts_with("level"))
            .collect()
    }

    /// Close the front end and open a realm.
    fn start_level(&mut self, level: u32, part: u8) {
        let seed = self.world.seed;
        let difficulty = self.world.difficulty;
        match load_retail(self.maps.as_deref(), level, part, seed, difficulty) {
            Some((world, path, briefing)) => {
                self.world = world;
                self.original_map = Some(path);
                self.briefing = briefing;
            }
            None => {
                self.world = World::start_with(seed, level, difficulty);
                self.original_map = None;
                self.briefing = Vec::new();
            }
        }
        self.world.script_state.transition_ended = false;
        self.menu = None;
        self.accumulator = 0.0;
        self.paused = false;
        self.drag = None;
        self.group_select = false;
        self.possessed = None;
        self.possessed_spell = None;
        self.possessed_chuck = false;
        self.carried = None;
        self.centre_heart();
        self.toast = None;
        self.subtitle = None;
        if self.movies {
            self.queue_cutscene(level);
            self.play_queued_movie();
        }
    }

    /// Close the front end and open one shipped map as its own game.
    ///
    /// A map is not a realm: it starts on its own trigger tree and keeps the
    /// campaign's films away. A map that will not build leaves the front end
    /// up with a note rather than starting something else.
    fn start_map(&mut self, name: &str) {
        let seed = self.world.seed;
        let difficulty = self.world.difficulty;
        let Some((world, path, briefing)) =
            load_map(self.maps.as_deref(), name, seed, difficulty)
        else {
            self.toast = Some((format!("Cannot open map {name}."), Instant::now()));
            return;
        };
        let label = if world.is_skirmish() {
            world.level_name().to_string()
        } else {
            name.to_string()
        };
        self.world = world;
        self.original_map = Some(path);
        self.briefing = briefing;
        self.world.script_state.transition_ended = false;
        self.menu = None;
        self.accumulator = 0.0;
        self.paused = false;
        self.drag = None;
        self.group_select = false;
        self.possessed = None;
        self.possessed_spell = None;
        self.possessed_chuck = false;
        self.carried = None;
        self.centre_heart();
        self.subtitle = None;
        self.toast = Some((
            format!(
                "Map {label}: {}x{}.",
                self.world.grid.width(),
                self.world.grid.height()
            ),
            Instant::now(),
        ));
    }

    /// Queue a film from `Data/Movies`, when the install ships it.
    fn queue_movie(&mut self, name: &str) {
        if let Some(path) = find_data(&format!("Movies/{name}")) {
            self.cutscene_queue.push_back(path);
        }
    }

    /// Queue the cutscene for a campaign level (`CutSceneLevel1.tgq` first).
    fn queue_cutscene(&mut self, level: u32) {
        self.queue_movie(&format!("CutSceneLevel{}.tgq", level + 1));
    }

    fn play_queued_movie(&mut self) {
        while self.cutscene.is_none() {
            let Some(path) = self.cutscene_queue.pop_front() else {
                return;
            };
            self.cutscene = Movie::open(&path, self.sound);
        }
    }

    /// Whether a cutscene is on screen; input dismisses it first.
    pub fn showing_movie(&self) -> bool {
        self.cutscene.is_some()
    }

    /// Stop the current film and any waiting behind it.
    pub fn skip_movie(&mut self) {
        self.cutscene = None;
        self.cutscene_queue.clear();
    }

    /// Decode the film's next frame; `false` when none is playing.
    fn tick_movie(&mut self, now: Instant) -> bool {
        let Some(movie) = self.cutscene.as_mut() else {
            return false;
        };
        if movie.advance(now) {
            return true;
        }
        self.cutscene = None;
        self.play_queued_movie();
        self.cutscene.is_some()
    }

    /// Build a level world from the player's install, when it is available.
    fn retail_world(&self, level: u32, part: u8) -> Option<World> {
        let dir = self.maps.as_deref()?;
        let loaded = freedkii_level::load_part(dir, level, part).ok()?;
        loaded
            .to_world(level, self.world.seed, self.world.difficulty)
            .ok()
    }

    /// The authored briefing lines for a level part, when the install ships
    /// them.
    fn retail_briefing(&self, level: u32, part: u8) -> Vec<String> {
        self.maps
            .as_deref()
            .and_then(|dir| freedkii_level::load_part(dir, level, part).ok())
            .and_then(|level| level.briefing)
            .map(|briefing| briefing.strings)
            .unwrap_or_default()
    }

    /// Build a named map's world again, for restart.
    fn map_world(&self, name: &str) -> Option<World> {
        let dir = self.maps.as_deref()?;
        let loaded = freedkii_level::load_named(dir, name).ok()?;
        loaded
            .to_map_world(self.world.seed, self.world.difficulty)
            .ok()
    }

    /// A named map's authored briefing lines.
    fn map_briefing(&self, name: &str) -> Vec<String> {
        self.maps
            .as_deref()
            .and_then(|dir| freedkii_level::load_named(dir, name).ok())
            .and_then(|level| level.briefing)
            .map(|briefing| briefing.strings)
            .unwrap_or_default()
    }

    /// Whether the opening briefing is still on screen.
    pub fn showing_briefing(&self) -> bool {
        !self.world.script_state.transition_ended && self.world.outcome.is_none()
    }

    /// Close the opening briefing and let the level run.
    pub fn begin_level(&mut self) {
        self.world.script_state.transition_ended = true;
        self.accumulator = 0.0;
    }

    /// Handle a press on the front end.
    fn menu_press(&mut self, x: i32, y: i32) {
        let Some(page) = self.menu.as_ref().map(|menu| menu.page) else {
            return;
        };
        match page {
            MenuPage::Title => {
                if let Some(menu) = self.menu.as_mut() {
                    menu.page = MenuPage::Main;
                }
            }
            MenuPage::Main => {
                for (index, _) in MENU_ITEMS.iter().enumerate() {
                    if !menu_button(index).contains(x, y) {
                        continue;
                    }
                    match index {
                        0 => self.start_level(0, 0),
                        1 => self.open_slots(false),
                        2 | 3 | 4 => {
                            let page = match index {
                                2 => MenuPage::Levels,
                                3 => MenuPage::Map,
                                _ => MenuPage::Maps,
                            };
                            if let Some(menu) = self.menu.as_mut() {
                                menu.page = page;
                            }
                        }
                        5 => {
                            self.sound = !self.sound;
                            self.toast = Some((
                                format!("Sound {}", if self.sound { "on" } else { "muted" }),
                                Instant::now(),
                            ));
                        }
                        6 => {
                            self.movies = !self.movies;
                            self.toast = Some((
                                format!("Films {}", if self.movies { "on" } else { "off" }),
                                Instant::now(),
                            ));
                        }
                        7 => {
                            let next = match self.world.difficulty {
                                Difficulty::Easy => Difficulty::Normal,
                                Difficulty::Normal => Difficulty::Hard,
                                Difficulty::Hard => Difficulty::Easy,
                            };
                            self.world.difficulty = next;
                            self.toast = Some((
                                format!("Difficulty: {}", next.name()),
                                Instant::now(),
                            ));
                        }
                        _ => self.quit_requested = true,
                    }
                    return;
                }
            }
            MenuPage::Levels | MenuPage::Map | MenuPage::Maps => {
                if menu_back().contains(x, y) {
                    if let Some(menu) = self.menu.as_mut() {
                        menu.page = MenuPage::Main;
                    }
                    return;
                }
                if page == MenuPage::Maps {
                    let names = self
                        .menu
                        .as_ref()
                        .map(|menu| menu.maps.clone())
                        .unwrap_or_default();
                    for (index, name) in names.iter().enumerate() {
                        if map_cell(index).contains(x, y) {
                            self.start_map(name);
                            return;
                        }
                    }
                } else if page == MenuPage::Levels {
                    for level in 0..20 {
                        if menu_cell(level).contains(x, y) {
                            self.start_level(level, 0);
                            return;
                        }
                    }
                } else {
                    // Markers are drawn in realm order, so a later realm
                    // covers an earlier one and takes the click.
                    let markers = self
                        .art
                        .as_ref()
                        .map(|art| art.markers.clone())
                        .unwrap_or_default();
                    for (level, _, rect) in markers.iter().rev() {
                        if rect.contains(x, y) {
                            self.start_level(level - 1, 0);
                            return;
                        }
                    }
                }
            }
        }
    }

    /// Map width in tiles.
    fn map_w(&self) -> i32 {
        self.world.grid.width()
    }

    /// Map height in tiles.
    fn map_h(&self) -> i32 {
        self.world.grid.height()
    }

    fn in_map(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.map_w() && y < self.map_h()
    }

    fn speed_multiplier(&self) -> f64 {
        [1.0, 2.0, 4.0][self.speed_index.min(2)]
    }

    fn speed_label(&self) -> &'static str {
        ["1X", "2X", "4X"][self.speed_index.min(2)]
    }

    fn half_size(&self) -> (i32, i32) {
        ZOOMS[self.zoom.min(ZOOMS.len() - 1)]
    }

    /// Whether the script asked for the cinematic widescreen view (action 38).
    fn widescreen(&self) -> bool {
        self.world.widescreen()
    }

    /// Top of the isometric view: the whole window while the script's
    /// widescreen view is on.
    fn view_top(&self) -> i32 {
        if self.widescreen() {
            0
        } else {
            VIEW_Y
        }
    }

    /// Bottom of the isometric view.
    fn view_bottom(&self) -> i32 {
        if self.widescreen() {
            LOGICAL_H
        } else {
            VIEW_Y + VIEW_H
        }
    }

    /// Height of the isometric view.
    fn view_height(&self) -> i32 {
        self.view_bottom() - self.view_top()
    }

    /// The vertical centre the isometric projection turns around.
    fn view_centre_y(&self) -> i32 {
        if self.widescreen() {
            LOGICAL_H / 2
        } else {
            VIEW_CY
        }
    }

    /// Screen position of a tile's top diamond.
    pub fn tile_centre(&self, x: i32, y: i32) -> (i32, i32) {
        let (half_w, half_h) = self.half_size();
        let dx = x as f64 - self.cam_x;
        let dy = y as f64 - self.cam_y;
        (
            VIEW_CX + ((dx - dy) * half_w as f64).round() as i32,
            self.view_centre_y() + ((dx + dy) * half_h as f64).round() as i32,
        )
    }

    /// Map coordinate under a screen point.
    pub fn screen_to_tile(&self, px: i32, py: i32) -> (i32, i32) {
        let (half_w, half_h) = self.half_size();
        let dx = (px - VIEW_CX) as f64 / half_w as f64;
        let dy = (py - self.view_centre_y()) as f64 / half_h as f64;
        (
            (self.cam_x + (dx + dy) / 2.0).round() as i32,
            (self.cam_y + (dy - dx) / 2.0).round() as i32,
        )
    }

    fn inside_diamond(&self, px: i32, py: i32, cx: i32, cy: i32) -> bool {
        let (half_w, half_h) = self.half_size();
        (px - cx).abs() * half_h + (py - cy).abs() * half_w <= half_w * half_h
    }

    fn tile_height(&self, tile: Tile) -> i32 {
        match tile {
            Tile::Rock | Tile::Gold | Tile::Gems => 10 * self.half_size().0 / 15,
            _ => 2,
        }
    }

    /// Pan the camera by whole tiles.
    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.cam_x = (self.cam_x + dx).clamp(-3.0, self.map_w() as f64 + 3.0);
        self.cam_y = (self.cam_y + dy).clamp(-3.0, self.map_h() as f64 + 3.0);
    }

    /// Pan from a screen-space drag.
    pub fn pan_screen(&mut self, dx: f64, dy: f64) {
        let (half_w, half_h) = self.half_size();
        let map_x = -(dx / half_w as f64 + dy / half_h as f64) / 2.0;
        let map_y = -(dy / half_h as f64 - dx / half_w as f64) / 2.0;
        self.pan(map_x, map_y);
    }

    /// Change zoom, keeping the camera point fixed.
    pub fn zoom_by(&mut self, delta: i32) {
        let next = (self.zoom as i32 + delta).clamp(0, ZOOMS.len() as i32 - 1);
        self.zoom = next as usize;
    }

    /// Put the heart in the middle of the view.
    pub fn centre_heart(&mut self) {
        self.cam_x = self.world.heart_at.0 as f64;
        self.cam_y = self.world.heart_at.1 as f64;
    }

    /// Advance the simulation by `dt` seconds.
    pub fn update(&mut self, dt: f64) {
        if self.tick_movie(Instant::now()) {
            self.collect_sound();
            return;
        }
        if self.menu_active() {
            self.collect_sound();
            return;
        }
        if self.paused || self.world.outcome.is_some() || self.showing_briefing() {
            self.collect_sound();
            return;
        }
        self.accumulator += dt.clamp(0.0, 0.1) * 12.0 * self.speed_multiplier();
        let mut steps = 0;
        while self.accumulator >= 1.0 && steps < 12 {
            self.world.step();
            self.accumulator -= 1.0;
            steps += 1;
        }
        if self.movies && self.world.campaign_complete && !self.outro_queued {
            self.outro_queued = true;
            self.queue_movie("BullfrogOutro.tgq");
            self.play_queued_movie();
        }
        if let Some((x, y)) = self.world.script_state.camera_target.take() {
            self.cam_x = x as f64;
            self.cam_y = y as f64;
        }
        // A scripted rotation still only centres the view, because the native
        // projection has a fixed isometric angle. A camera path pans it: the
        // retail player runs keyframes at 30/s and mixes neighbouring
        // positions, which this follows; its rotation and lens stay unrendered.
        if let Some((path, point, once)) = self.world.script_state.camera_path.take() {
            self.begin_camera_path(path, point, once);
        }
        if let Some((degrees, millis)) = self.world.script_state.camera_rotation.take() {
            self.toast = Some((
                format!(
                    "The camera turns {degrees} degrees around the action point in {:.1} seconds.",
                    millis as f64 / 1000.0
                ),
                Instant::now(),
            ));
        }
        if let Some(mode) = self.world.script_state.speed.take() {
            self.speed_index = usize::from(mode).min(2);
        }
        if let Some(id) = self.possessed {
            match self
                .world
                .creatures
                .iter()
                .find(|creature| creature.id == id)
            {
                Some(creature) => {
                    self.cam_x = creature.at.0 as f64;
                    self.cam_y = creature.at.1 as f64;
                }
                None => {
                    self.possessed = None;
                    self.possessed_spell = None;
                    self.possessed_chuck = false;
                    self.group_select = false;
                    self.world.release_possession();
                    self.toast = Some((
                        "Your possessed creature has fallen.".to_string(),
                        Instant::now(),
                    ));
                }
            }
        }
        self.advance_camera_flight(dt);
        self.collect_sound();
    }

    /// Begin a `Follow Camera Path` (script action 31). The action point is
    /// the origin the shipped coordinates are relative to; the original adds
    /// its centre and half a tile, starts intro paths seven keyframes in and
    /// every path half a keyframe in, then 30 keyframes/s carry the camera
    /// along. Looping is not established, so a path always plays once.
    fn begin_camera_path(&mut self, id: u8, point: u8, once: bool) {
        let anchor = self
            .world
            .script
            .as_ref()
            .and_then(|script| script.action_point(point))
            .map(|(start, end)| {
                (
                    f64::from(start.0 + end.0) / 2.0,
                    f64::from(start.1 + end.1) / 2.0,
                )
            })
            .unwrap_or((self.cam_x, self.cam_y));
        self.camera_flight = None;
        let Some(path) = load_camera_path(id) else {
            self.toast = Some((
                format!("Camera path {id} is not in Paths.WAD."),
                Instant::now(),
            ));
            return;
        };
        // The original starts intro paths (50..99) seven keyframes in and
        // every path half a frame in (`0x4433d6`, `0x4433f2`).
        let start = freedkii_wad::kcs::start_frame(id).min(path.len().saturating_sub(1));
        let fraction = freedkii_wad::kcs::START_FRACTION;
        if let Some(position) = path.sample_position(start, fraction) {
            self.cam_x = anchor.0 + f64::from(position[0]) + 0.5;
            self.cam_y = anchor.1 + f64::from(position[1]) + 0.5;
        }
        let seconds = path.duration_seconds_from(start);
        self.toast = Some((
            format!(
                "Following camera path {id} for {seconds:.1}s{}",
                if once { " once" } else { "" }
            ),
            Instant::now(),
        ));
        self.camera_flight = Some(CameraFlight {
            path,
            frame: start,
            fraction,
            anchor,
        });
    }

    /// Advance a camera flight by real time. The original's step is
    /// `elapsed_ms * 0.03` keyframes, with the fraction kept for the next
    /// update, and the last keyframe left on screen when the path ends.
    fn advance_camera_flight(&mut self, dt: f64) {
        let Some(flight) = self.camera_flight.as_mut() else {
            return;
        };
        let last = flight.path.len().saturating_sub(1);
        flight.fraction += dt.clamp(0.0, 0.1) as f32 * freedkii_wad::kcs::KEYFRAMES_PER_SECOND;
        while flight.fraction >= 1.0 && flight.frame < last {
            flight.fraction -= 1.0;
            flight.frame += 1;
        }
        if flight.frame >= last {
            flight.fraction = 0.0;
        }
        let position = flight.path.sample_position(flight.frame, flight.fraction);
        let anchor = flight.anchor;
        let finished = flight.frame >= last;
        if let Some(position) = position {
            self.cam_x = anchor.0 + f64::from(position[0]) + 0.5;
            self.cam_y = anchor.1 + f64::from(position[1]) + 0.5;
        }
        if finished {
            self.camera_flight = None;
        }
    }

    fn collect_sound(&mut self) {
        let events = std::mem::take(&mut self.world.events);
        let speeches = std::mem::take(&mut self.world.script_state.speeches);
        if !self.sound {
            return;
        }
        // The level's own recorded voice, addressed like its text table. The
        // subtitle stays up for roughly as long as the line takes.
        if let Some(id) = speeches.last() {
            let text = self
                .world
                .script
                .as_ref()
                .and_then(|script| script.speech_line(*id))
                .map(str::to_string);
            let bank = self
                .world
                .script
                .as_ref()
                .and_then(|script| script.speech_bank.clone());
            if let (Some(text), Some(bank)) = (text, bank) {
                if let Some(ms) = freedkii_audio::play_speech(&bank, *id as usize) {
                    let hold = Duration::from_millis(u64::from(ms).clamp(2_000, 12_000));
                    self.subtitle = Some((text, Instant::now() + hold));
                }
            }
        }
        if events.is_empty() {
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
            let (rx, ry) = self.screen_to_tile(px, probe_y);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (x, y) = (rx + dx, ry + dy);
                    if !self.in_map(x, y) {
                        continue;
                    }
                    let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
                    let (cx, cy) = self.tile_centre(x, y);
                    let top = cy - self.tile_height(tile);
                    if self.inside_diamond(px, py, cx, top) {
                        return Some((x, y));
                    }
                }
            }
        }
        let (x, y) = self.screen_to_tile(px, py - 6);
        if self.in_map(x, y) {
            Some((x, y))
        } else {
            None
        }
    }

    /// Set the hovered tile from a screen point.
    pub fn hover_at(&mut self, px: i32, py: i32) {
        self.pointer = Some((px, py));
        self.hover = if px >= 0
            && py >= self.view_top()
            && px < VIEW_W
            && py < self.view_bottom()
        {
            self.pick_tile(px, py)
        } else {
            None
        };
    }

    /// Handle a mouse press in logical frame coordinates.
    pub fn press(&mut self, x: i32, y: i32, button: Click) {
        self.press_with(x, y, button);
    }

    /// Handle a mouse press. A left click while the possessed group-select
    /// key is active adds the creature under the cursor to the group instead
    /// of attacking it, the gesture in the shipped manual's 15.3.1.
    pub fn press_with(&mut self, x: i32, y: i32, button: Click) {
        if self.showing_movie() {
            self.skip_movie();
            return;
        }
        if self.slots_open() {
            self.slot_press(x, y, button);
            return;
        }
        if self.menu_active() {
            self.menu_press(x, y);
            return;
        }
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

        if self.showing_briefing() {
            self.begin_level();
            return;
        }

        if self.temple_panel.is_some() {
            let lines = temple_recipe_lines(&self.world);
            if temple_close_rect(lines.len()).contains(x, y) {
                self.temple_panel = None;
                return;
            }
        }

        if !self.widescreen() {
            if minimap_rect().contains(x, y) {
                self.click_minimap(x, y);
                return;
            }
            if y >= VIEW_Y + VIEW_H {
                self.click_bar(x, y);
                return;
            }
        }
        if y < self.view_top() {
            return;
        }
        let Some((tx, ty)) = self.pick_tile(x, y) else {
            return;
        };
        if self.carried.is_some() {
            if button == Click::Left {
                self.drop_carried((tx, ty));
            }
            return;
        }
        if button == Click::Left
            && !matches!(self.mode, Mode::Dig | Mode::Rooms)
            && matches!(self.world.grid.get(tx, ty), Some(Tile::Temple))
        {
            self.temple_panel = if self.temple_panel == Some((tx, ty)) {
                None
            } else {
                Some((tx, ty))
            };
            return;
        }
        if button == Click::Left {
            if self.world.specials.iter().any(|special| special.at == (tx, ty)) {
                if let Ok(message) = self.world.use_special_at((tx, ty)) {
                    self.toast = Some((message, Instant::now()));
                }
                return;
            }
        }
        if button == Click::Left {
            if self
                .world
                .spellbooks
                .iter()
                .any(|book| book.at == (tx, ty))
            {
                if let Ok(message) = self.world.use_spellbook_at((tx, ty)) {
                    self.toast = Some((message, Instant::now()));
                }
                return;
            }
        }
        if button == Click::Left && self.world.gold_piles.iter().any(|pile| pile.at == (tx, ty)) {
            self.pick_up_gold((tx, ty));
            return;
        }
        if self.possessed.is_some() && button == Click::Left {
            if self.group_select {
                self.add_to_possessed_group((tx, ty));
            } else if self.possessed_chuck {
                self.possessed_chuck_at((tx, ty));
            } else if let Some(slot) = self.possessed_spell {
                self.possessed_cast_at((tx, ty), slot);
            } else {
                self.possessed_attack_at((tx, ty));
            }
            return;
        }
        // A right click while possessing sends the followers to the tile.
        // The original's command table is unrecovered, so this is a port
        // policy built on the shipped script action's own walk-to-a-point
        // path (`World::order_group_move`).
        if self.possessed.is_some() && button == Click::Right && self.world.group_count() > 0 {
            self.order_group((tx, ty));
            return;
        }
        if button == Click::Right {
            self.drag = None;
            self.sell(tx, ty);
        } else if matches!(self.mode, Mode::Rooms | Mode::Dig) {
            // Both orders are areas: a room rectangle, or an area tagged for
            // the imps to dig. A click without a drag tags a single tile.
            self.drag = Some((tx, ty));
        } else {
            self.act(tx, ty);
        }
    }

    fn click_bar(&mut self, x: i32, y: i32) {
        for (index, mode) in Mode::TABS.iter().enumerate() {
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
        if save_rect().contains(x, y) {
            self.open_slots(true);
            return;
        }
        if load_rect().contains(x, y) {
            self.open_slots(false);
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
                        Mode::Rooms => self.room_index = index,
                        Mode::Creatures => self.creature_index = index,
                        Mode::Spells => self.spell_index = index,
                        Mode::Workshop => self.workshop_index = index,
                        _ => {}
                    }
                    // The trigger editor reports palette presses by object
                    // kind and 1-based record, not by FreeDKII's menu slot.
                    let button = match self.mode {
                        Mode::Rooms => RoomKind::ALL.get(index).map(|room| (1, room.kwd_index())),
                        Mode::Creatures => CreatureKind::ALL
                            .get(index)
                            .map(|kind| (2, kind.kwd_index())),
                        Mode::Spells => Spell::ALL.get(index).map(|spell| (5, spell.kwd_index())),
                        Mode::Workshop if index < TrapKind::ALL.len() => {
                            Some((4, TrapKind::ALL[index].kwd_index()))
                        }
                        Mode::Workshop => {
                            let door = index - TrapKind::ALL.len();
                            DoorKind::ALL.get(door).map(|door| (3, door.kwd_index()))
                        }
                        _ => None,
                    };
                    if let Some((kind, id)) = button {
                        self.world.note_gui_button(kind, id);
                    }
                    if !self.palette_open(index) {
                        let note = self
                            .palette_target(index)
                            .map(|target| self.withheld(target).trim().to_string());
                        if let Some(note) = note {
                            self.toast = Some((note, Instant::now()));
                        }
                    }
                    return;
                }
            }
        }
    }

    fn click_minimap(&mut self, x: i32, y: i32) {
        let (cx, cy) = minimap_centre();
        let map_w = 96.0;
        let map_h = 62.0;
        let tx = (x - (cx - 48)) as f64 / map_w * self.map_w() as f64;
        let ty = (y - (cy - 31)) as f64 / map_h * self.map_h() as f64;
        if self.in_map(tx as i32, ty as i32) {
            self.cam_x = tx;
            self.cam_y = ty;
        }
    }

    /// Finish a drag on mouse release.
    pub fn release(&mut self, x: i32, y: i32) {
        let Some((sx, sy)) = self.drag.take() else {
            return;
        };
        let (ex, ey) = if x >= 0
            && y >= self.view_top()
            && x < VIEW_W
            && y < self.view_bottom()
        {
            self.pick_tile(x, y).unwrap_or((sx, sy))
        } else {
            (sx, sy)
        };
        let left = sx.min(ex);
        let top = sy.min(ey);
        if self.mode == Mode::Dig {
            self.world.dig_area(left, top, sx.max(ex), sy.max(ey));
            self.toast = None;
            self.collect_sound();
            return;
        }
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
            Mode::Rooms => self.world.build(
                x,
                y,
                1,
                1,
                RoomKind::ALL[self.room_index.min(RoomKind::ALL.len() - 1)],
            ),
            Mode::Sell => self.world.sell(x, y),
            Mode::Creatures => self
                .world
                .summon(CreatureKind::ALL[self.creature_index.min(CreatureKind::ALL.len() - 1)]),
            // A spell is cast where it is clicked, the way the hand aims it:
            // Heal mends that creature, the strikes hit that hero.
            Mode::Spells => self
                .world
                .cast_at(Spell::ALL[self.spell_index.min(Spell::ALL.len() - 1)], (x, y)),
            Mode::Workshop => {
                if self.workshop_index < TrapKind::ALL.len() {
                    self.world.place_trap(
                        x,
                        y,
                        TrapKind::ALL[self.workshop_index.min(TrapKind::ALL.len() - 1)],
                    )
                } else {
                    let index =
                        (self.workshop_index - TrapKind::ALL.len()).min(DoorKind::ALL.len() - 1);
                    self.world.place_door(x, y, DoorKind::ALL[index])
                }
            }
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

    /// The palette button the level script flashed, as a tab and an entry.
    /// The script names the object the same way a press reports it: kind 1
    /// room, 2 creature, 3 door, 4 trap and 5 spell, with a 1-based record.
    fn flashed_palette(&self) -> Option<(Mode, usize)> {
        let (kind, id) = *self.world.script_state.flashed_buttons.last()?;
        match kind {
            1 => {
                let index = RoomKind::ALL
                    .iter()
                    .position(|room| room.kwd_index() == id)?;
                Some((Mode::Rooms, index))
            }
            2 => {
                let index = CreatureKind::ALL
                    .iter()
                    .position(|kind| kind.kwd_index() == id)?;
                Some((Mode::Creatures, index))
            }
            3 => {
                let index = DoorKind::ALL
                    .iter()
                    .position(|door| door.kwd_index() == id)?;
                Some((Mode::Workshop, TrapKind::ALL.len() + index))
            }
            4 => {
                let index = TrapKind::ALL
                    .iter()
                    .position(|trap| trap.kwd_index() == id)?;
                Some((Mode::Workshop, index))
            }
            5 => {
                let index = Spell::ALL
                    .iter()
                    .position(|spell| spell.kwd_index() == id)?;
                Some((Mode::Spells, index))
            }
            _ => None,
        }
    }

    /// Whether the realm offers the palette slot under `index`.
    fn palette_open(&self, index: usize) -> bool {
        match self.mode {
            Mode::Rooms => RoomKind::ALL
                .get(index)
                .map(|room| self.world.room_available(*room))
                .unwrap_or(false),
            Mode::Spells => Spell::ALL
                .get(index)
                .map(|spell| self.world.spell_available(*spell))
                .unwrap_or(false),
            Mode::Workshop if index < TrapKind::ALL.len() => TrapKind::ALL
                .get(index)
                .map(|trap| self.world.trap_available(*trap))
                .unwrap_or(false),
            Mode::Workshop => DoorKind::ALL
                .get(index - TrapKind::ALL.len())
                .map(|door| self.world.door_available(*door))
                .unwrap_or(false),
            Mode::Creatures | Mode::Dig | Mode::Sell => true,
        }
    }

    /// The research target a palette slot would unlock, if it is one.
    fn palette_target(&self, index: usize) -> Option<ResearchTarget> {
        match self.mode {
            Mode::Rooms => RoomKind::ALL
                .get(index)
                .map(|room| ResearchTarget::Room(*room)),
            Mode::Creatures => CreatureKind::ALL
                .get(index)
                .map(|kind| ResearchTarget::Creature(*kind)),
            Mode::Spells => Spell::ALL
                .get(index)
                .map(|spell| ResearchTarget::Spell(*spell)),
            Mode::Workshop => TrapKind::ALL
                .get(index)
                .map(|trap| ResearchTarget::Trap(*trap)),
            Mode::Dig | Mode::Sell => None,
        }
    }

    /// Why the realm withholds `target`, as the details line spells it out.
    ///
    /// The original shows a researchable object greyed out and studies it in
    /// order, so the slot says how far the library has got rather than only
    /// that the realm has not opened it.
    fn withheld(&self, target: ResearchTarget) -> String {
        match self.world.research_queue_position(target) {
            Some(1) => format!("  RESEARCH {}%", self.world.research_percent()),
            Some(_) => "  RESEARCH QUEUED".to_string(),
            None => "  NOT OFFERED HERE".to_string(),
        }
    }

    fn palette_len(&self) -> usize {
        match self.mode {
            Mode::Rooms => RoomKind::ALL.len(),
            Mode::Creatures => CreatureKind::ALL.len(),
            Mode::Spells => Spell::ALL.len(),
            Mode::Workshop => TrapKind::ALL.len() + DoorKind::ALL.len(),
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
            Mode::Rooms => self.room_index = (self.room_index + offset) % len,
            Mode::Creatures => self.creature_index = (self.creature_index + offset) % len,
            Mode::Spells => self.spell_index = (self.spell_index + offset) % len,
            Mode::Workshop => self.workshop_index = (self.workshop_index + offset) % len,
            _ => {}
        }
    }

    /// Toggle pause.
    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    /// Toggle Insert's sniper view: zoom out to the closest view and
    /// restore the previous zoom on the second press.
    pub fn toggle_sniper_view(&mut self) {
        if self.sniper_view {
            self.zoom = self.zoom_before_sniper;
            self.sniper_view = false;
            self.toast =
                Some(("Sniper view off.".to_string(), Instant::now()));
        } else {
            self.zoom_before_sniper = self.zoom;
            self.zoom = ZOOMS.len() - 1;
            self.sniper_view = true;
            self.toast = Some(("Sniper view.".to_string(), Instant::now()));
        }
    }

    /// Fire while possessing: use the selected spell, armed Dwarf
    /// Chucking or melee attack at the hovered tile (manual 15.2's
    /// Space). Returns false when not possessing, so Space still pauses.
    pub fn fire_possessed(&mut self) -> bool {
        let Some(id) = self.possessed else {
            return false;
        };
        let fallback = self
            .world
            .creatures
            .iter()
            .find(|creature| creature.id == id)
            .map(|creature| {
                (
                    creature.at.0 + creature.facing.0,
                    creature.at.1 + creature.facing.1,
                )
            });
        let Some(at) = self.hover.or(fallback) else {
            return true;
        };
        if self.possessed_chuck {
            self.possessed_chuck_at(at);
        } else if let Some(slot) = self.possessed_spell {
            self.possessed_cast_at(at, slot);
        } else {
            self.possessed_attack_at(at);
        }
        true
    }

    /// Cycle simulation speed.
    pub fn cycle_speed(&mut self) {
        self.speed_index = (self.speed_index + 1) % 3;
    }

    /// Toggle event sound. Muting also silences the film on screen, while the
    /// frames keep coming.
    pub fn toggle_sound(&mut self) {
        self.sound = !self.sound;
        if !self.sound {
            if let Some(movie) = self.cutscene.as_mut() {
                movie.mute();
            }
        }
    }

    /// Take direct control of the creature under the cursor, or release it.
    pub fn toggle_possession(&mut self) {
        if self.possessed.is_some() {
            self.release_possession();
            return;
        }
        if self.carried.is_some() {
            self.toast = Some((
                "Drop what you are carrying before possessing another.".to_string(),
                Instant::now(),
            ));
            return;
        }
        let Some((x, y)) = self.hover else {
            self.toast = Some((
                "Hover a creature, then press V.".to_string(),
                Instant::now(),
            ));
            return;
        };
        let Some(creature) = self.world.creature_at((x, y)) else {
            self.toast = Some((
                "There is no creature under the cursor.".to_string(),
                Instant::now(),
            ));
            return;
        };
        if creature.is_rival(self.world.keeper_id()) {
            self.toast = Some((
                "That creature serves another Keeper.".to_string(),
                Instant::now(),
            ));
            return;
        }
        let (id, at, kind) = (creature.id, creature.at, creature.kind);
        self.possessed = Some(id);
        self.possessed_spell = None;
        self.possessed_chuck = false;
        self.group_select = false;
        self.world.note_possession(id);
        self.cam_x = at.0 as f64;
        self.cam_y = at.1 as f64;
        self.toast = Some((
            format!("Possessing {}. V releases.", kind.name()),
            Instant::now(),
        ));
    }

    /// Leave possession. The party disbands, as manual 15.3.1 says.
    pub fn release_possession(&mut self) -> bool {
        let had = self.possessed.take().is_some();
        self.possessed_spell = None;
        self.possessed_chuck = false;
        self.group_select = false;
        self.sniper_view = false;
        if had {
            self.world.release_possession();
            self.toast = Some(("Possession released.".to_string(), Instant::now()));
        }
        had
    }

    /// Add the creature under the cursor to the possessed group.
    fn add_to_possessed_group(&mut self, at: (i32, i32)) {
        let Some(creature) = self.world.creature_at(at) else {
            self.toast = Some((
                "Click a creature to add it; 7 again stops selecting.".to_string(),
                Instant::now(),
            ));
            return;
        };
        let id = creature.id;
        match self.world.add_to_group(id) {
            Ok(true) => {
                let count = self.world.group_count();
                self.toast = Some((
                    format!("Group: {count} follower{}.", if count == 1 { "" } else { "s" }),
                    Instant::now(),
                ));
            }
            Ok(false) => {
                self.toast = Some(("That creature already follows.".to_string(), Instant::now()));
            }
            Err(message) => self.toast = Some((message, Instant::now())),
        }
    }

    /// Release the possessed group (Ctrl+G).
    pub fn release_possessed_group(&mut self) -> usize {
        let count = self.world.group_count() as usize;
        self.world.clear_group();
        self.group_select = false;
        if count > 0 {
            self.toast = Some((
                format!("Released {count} follower{}.", if count == 1 { "" } else { "s" }),
                Instant::now(),
            ));
        }
        count
    }

    /// Pick up the creature under the cursor, or drop the carried one.
    pub fn toggle_carry(&mut self) {
        if self.carried.is_some() {
            match self.hover {
                Some(at) => self.drop_carried(at),
                None => {
                    self.toast = Some((
                        "Move the cursor onto a floor tile to drop it.".to_string(),
                        Instant::now(),
                    ));
                }
            }
            return;
        }
        if self.possessed.is_some() {
            self.release_possession();
        }
        let Some(at) = self.hover else {
            self.toast = Some((
                "Hover a pile, captive or creature, then press H to pick it up.".to_string(),
                Instant::now(),
            ));
            return;
        };
        if self.world.gold_piles.iter().any(|pile| pile.at == at) {
            self.pick_up_gold(at);
            return;
        }
        if let Some(index) = self
            .world
            .prisoners
            .iter()
            .position(|prisoner| prisoner.at == at)
        {
            let prisoner = self.world.prisoners.remove(index);
            self.carried = Some(Carried::Prisoner(prisoner));
            self.drag = None;
            self.toast = Some((
                "Carrying a captive. Drop it in the temple to offer it, or on a floor tile."
                    .to_string(),
                Instant::now(),
            ));
            return;
        }
        let Some(index) = self.world.creatures.iter().position(|creature| {
            creature.at == at && !creature.is_rival(self.world.keeper_id())
        }) else {
            self.toast = Some((
                "There is no creature under the cursor.".to_string(),
                Instant::now(),
            ));
            return;
        };
        let creature = self.world.creatures.remove(index);
        self.carried = Some(Carried::Creature(creature));
        self.world.note_creature_picked_up();
        self.drag = None;
        self.toast = Some((
            "Carrying a creature. Click a floor tile or press H to drop it.".to_string(),
            Instant::now(),
        ));
    }

    fn drop_carried(&mut self, at: (i32, i32)) {
        let Some(carried) = self.carried.take() else {
            return;
        };
        let mut creature = match carried {
            Carried::Creature(creature) => creature,
            Carried::Prisoner(prisoner) => {
                if at.0 < 0
                    || at.1 < 0
                    || at.0 >= self.map_w()
                    || at.1 >= self.map_h()
                    || !matches!(self.world.grid.get(at.0, at.1), Some(tile) if tile.is_walkable())
                {
                    self.carried = Some(Carried::Prisoner(prisoner));
                    self.toast = Some((
                        "A captive can only be put down on open ground.".to_string(),
                        Instant::now(),
                    ));
                    return;
                }
                let temple =
                    matches!(self.world.grid.get(at.0, at.1), Some(Tile::Temple));
                self.world.prisoners.push(Prisoner { at, ..prisoner });
                if temple {
                    let outcome = self.world.check_temple_sacrifice();
                    self.toast = Some((sacrifice_message(outcome), Instant::now()));
                } else {
                    self.toast = None;
                }
                return;
            }
            Carried::Gold(amount) => {
                match self.world.drop_gold(at, amount) {
                    Ok(()) => self.toast = None,
                    Err(message) => {
                        self.carried = Some(Carried::Gold(amount));
                        self.toast = Some((message, Instant::now()));
                    }
                }
                return;
            }
        };
        if at.0 < 0
            || at.1 < 0
            || at.0 >= self.map_w()
            || at.1 >= self.map_h()
            || !matches!(self.world.grid.get(at.0, at.1), Some(tile) if tile.is_walkable())
        {
            self.carried = Some(Carried::Creature(creature));
            self.toast = Some((
                "A creature can only be dropped on open ground.".to_string(),
                Instant::now(),
            ));
            return;
        }
        if self.world.creature_at(at).is_some()
            || self.world.heroes.iter().any(|hero| hero.at == at)
        {
            self.carried = Some(Carried::Creature(creature));
            self.toast = Some((
                "Something is already standing there.".to_string(),
                Instant::now(),
            ));
            return;
        }
        let temple = matches!(self.world.grid.get(at.0, at.1), Some(Tile::Temple));
        creature.at = at;
        creature.drop_stun();
        creature.sacrificing = temple;
        let id = creature.id;
        self.world.creatures.push(creature);
        self.world.note_creature_dropped();
        if temple {
            let outcome = self.world.offer_temple_sacrifice(id);
            self.toast = Some((sacrifice_message(outcome), Instant::now()));
        } else {
            self.toast = None;
        }
    }

    /// Lift the gold pile under `at` with the Hand of Evil.
    fn pick_up_gold(&mut self, at: (i32, i32)) {
        let Some(amount) = self.world.pick_up_gold(at) else {
            return;
        };
        self.carried = Some(Carried::Gold(amount));
        self.drag = None;
        self.toast = Some((
            format!("Carrying {amount} gold. Click a treasury or floor tile, or press H."),
            Instant::now(),
        ));
    }

    /// Left-click while possessing. An enemy on the tile names the group's
    /// attack target — the click handler's attack path (`0x5083e0`), which
    /// stores the thing tag (`player+0x4c3`) with the `0x50b3c0` tick
    /// (`+0x4c5`) — so the followers turn on what the Keeper attacks
    /// (manual 15.3.1). A tile with no enemy keeps the old behaviour: the
    /// possessed creature strikes its nearest hero in reach.
    fn possessed_attack_at(&mut self, at: (i32, i32)) {
        let Some(id) = self.possessed else {
            return;
        };
        let target = self
            .world
            .heroes
            .iter()
            .find(|hero| hero.at == at)
            .map(|hero| PossessedTarget::Hero(hero.id))
            .or_else(|| {
                let keeper = self.world.keeper_id();
                self.world
                    .creatures
                    .iter()
                    .find(|creature| {
                        creature.at == at && creature.hp > 0 && creature.is_rival(keeper)
                    })
                    .map(|creature| PossessedTarget::Creature(creature.id))
            });
        if let Some(target) = target {
            match self.world.order_possessed_attack(target) {
                Ok(()) => {
                    self.toast = None;
                    let _ = self.world.creature_attack_target(id, target);
                }
                Err(message) => self.toast = Some((message, Instant::now())),
            }
        } else {
            match self.world.creature_attack(id) {
                Ok(()) => self.toast = None,
                Err(message) => self.toast = Some((message, Instant::now())),
            }
        }
        self.collect_sound();
    }

    /// Select the possessed creature's spell row, or `None` for melee.
    fn select_possessed_spell(&mut self, slot: Option<usize>) {
        let Some(id) = self.possessed else {
            return;
        };
        self.group_select = false;
        self.possessed_chuck = false;
        self.possessed_spell = slot;
        let label = match slot {
            None => "Melee attack selected.".to_string(),
            Some(index) => {
                let spell = self
                    .world
                    .creatures
                    .iter()
                    .find(|creature| creature.id == id)
                    .and_then(|creature| {
                        creature.kind.spell_slots().get(index)
                    })
                    .map(|row| row.spell.name());
                match spell {
                    Some(name) => format!("{name} selected."),
                    None => format!("Spell slot {} is empty.", index + 1),
                }
            }
        };
        self.toast = Some((label, Instant::now()));
    }

    /// Cast the selected possessed spell row toward the clicked tile.
    fn possessed_cast_at(&mut self, at: (i32, i32), slot: usize) {
        let Some(id) = self.possessed else {
            return;
        };
        let Some(origin) = self
            .world
            .creatures
            .iter()
            .find(|creature| creature.id == id)
            .map(|creature| creature.at)
        else {
            return;
        };
        let facing = (at.0 - origin.0, at.1 - origin.1);
        match self.world.cast_possessed_spell(id, slot, facing) {
            Ok(()) => self.toast = None,
            Err(message) => self.toast = Some((message, Instant::now())),
        }
        self.collect_sound();
    }

    /// Run the possessed creature's primary or secondary ability (keys 5/6).
    fn possessed_ability(&mut self, primary: bool) {
        let Some(id) = self.possessed else {
            return;
        };
        let bile_demon = self.world.creatures.iter().any(|creature| {
            creature.id == id && creature.kind == CreatureKind::BileDemon
        });
        if primary && bile_demon {
            self.possessed_chuck = !self.possessed_chuck;
            if self.possessed_chuck {
                self.group_select = false;
                self.possessed_spell = None;
                self.toast = Some((
                    "Dwarf Chucking: click an Imp, then a tile to throw it."
                        .to_string(),
                    Instant::now(),
                ));
            } else {
                self.toast = Some((
                    "Dwarf Chucking cancelled.".to_string(),
                    Instant::now(),
                ));
            }
            return;
        }
        match self.world.possessed_ability(id, primary) {
            Ok(message) | Err(message) => {
                self.toast = Some((message, Instant::now()));
            }
        }
        self.collect_sound();
    }

    /// Resolve one Dwarf Chucking click, picking up or throwing the Imp.
    fn possessed_chuck_at(&mut self, at: (i32, i32)) {
        let Some(id) = self.possessed else {
            return;
        };
        match self.world.possessed_chuck(id, at) {
            Ok(message) => {
                self.toast = Some((message, Instant::now()));
                if self.world.held_creature().is_none() {
                    self.possessed_chuck = false;
                }
            }
            Err(message) => {
                self.toast = Some((message, Instant::now()));
            }
        }
        self.collect_sound();
    }

    /// Send the possessed group to a tile.
    fn order_group(&mut self, at: (i32, i32)) {
        match self.world.order_group_move(at) {
            Ok(count) => {
                self.toast = Some((
                    format!(
                        "{count} creature{} to ({}, {}).",
                        if count == 1 { " marches" } else { "s march" },
                        at.0,
                        at.1
                    ),
                    Instant::now(),
                ))
            }
            Err(message) => self.toast = Some((message, Instant::now())),
        }
    }

    fn move_possessed_with(
        &mut self,
        dx: i32,
        dy: i32,
        shift: bool,
        control: bool,
    ) {
        let Some(id) = self.possessed else {
            return;
        };
        let _ = self.world.set_possessed_movement(id, shift && !control);
        let _ = self.world.set_possessed_creeping(id, control && !shift);
        match self.world.move_creature(id, dx, dy) {
            Ok(()) => self.toast = None,
            Err(message) => self.toast = Some((message, Instant::now())),
        }
    }

    fn slap_hovered(&mut self) {
        let Some((x, y)) = self.hover else {
            return;
        };
        match self.world.slap(x, y) {
            Ok(()) => self.toast = None,
            Err(message) => self.toast = Some((message, Instant::now())),
        }
    }

    /// Restart the current level, or the named map the game opened on.
    pub fn restart(&mut self) {
        let (seed, level, difficulty) = (self.world.seed, self.world.level, self.world.difficulty);
        let part = self.world.map_part;
        if let Some(name) = self.world.map_name.clone() {
            match self.map_world(&name) {
                Some(world) => {
                    self.world = world;
                    self.briefing = self.map_briefing(&name);
                }
                None => {
                    self.toast = Some((
                        format!("Could not reload map {name}."),
                        Instant::now(),
                    ));
                    return;
                }
            }
        } else {
            self.world = self
                .retail_world(level, part)
                .unwrap_or_else(|| World::start_with(seed, level, difficulty));
            self.briefing = self.retail_briefing(level, part);
        }
        self.world.script_state.transition_ended = false;
        self.accumulator = 0.0;
        self.paused = false;
        self.drag = None;
        self.group_select = false;
        self.possessed = None;
        self.possessed_spell = None;
        self.possessed_chuck = false;
        self.carried = None;
        self.temple_panel = None;
        self.centre_heart();
        self.toast = None;
        self.subtitle = None;
    }

    /// Descend to the next level after a victory, keeping the original map,
    /// its script and the army that survived this one.
    pub fn next_level(&mut self) {
        if self.world.is_skirmish() {
            self.toast = Some((
                "This map has no next realm.".to_string(),
                Instant::now(),
            ));
            return;
        }
        if self.world.outcome != Some(Outcome::Victory) {
            self.toast = Some(("You must win this level first.".to_string(), Instant::now()));
            return;
        }
        // The original splits some realms over several maps; every part is a
        // mission, so the next one is played before the next realm.
        let (level, part) = match self.maps.as_deref() {
            Some(dir)
                if freedkii_level::part_count(dir, self.world.level) > self.world.map_part + 1 =>
            {
                (self.world.level, self.world.map_part + 1)
            }
            _ => (self.world.level + 1, 0),
        };
        let next = match self.retail_world(level, part) {
            Some(retail) => Some(self.world.carry_into(retail)),
            None => self.world.next_level().ok(),
        };
        match next {
            Some(next) => {
                self.world = next;
                self.briefing = self.retail_briefing(level, part);
                self.world.script_state.transition_ended = false;
                self.accumulator = 0.0;
                self.paused = false;
                self.drag = None;
                self.group_select = false;
                self.possessed = None;
                self.carried = None;
                self.temple_panel = None;
                self.centre_heart();
                self.toast = None;
                self.subtitle = None;
                if self.movies {
                    self.queue_cutscene(level);
                    self.play_queued_movie();
                }
            }
            None => {
                let message = self
                    .world
                    .next_level()
                    .err()
                    .unwrap_or_else(|| "You must win this level first.".to_string());
                self.toast = Some((message, Instant::now()));
            }
        }
    }

    /// Write a quicksave beside the working directory.
    pub fn quicksave(&mut self) {
        if self.carried.is_some() {
            self.toast = Some((
                "Drop what you are carrying before saving.".to_string(),
                Instant::now(),
            ));
            return;
        }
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
            Ok(mut world) => {
                // The save carries flags and timers but no trigger nodes, so
                // attach the level's authored script again.
                if let Some(script) = self
                    .maps
                    .as_deref()
                    .and_then(|dir| match &world.map_name {
                        Some(name) => freedkii_level::load_named(dir, name).ok(),
                        None => freedkii_level::load_part(dir, world.level, world.map_part).ok(),
                    })
                    .and_then(|level| level.script())
                {
                    world.reattach_script(script);
                }
                self.world = world;
                // A loaded game skips the opening transition.
                self.world.script_state.transition_ended = true;
                self.accumulator = 0.0;
                self.paused = false;
                self.drag = None;
                self.group_select = false;
                self.possessed = None;
                self.carried = None;
                self.centre_heart();
                self.subtitle = None;
                self.toast = Some(("Quicksave loaded.".to_string(), Instant::now()));
            }
            Err(message) => self.toast = Some((message, Instant::now())),
        }
    }

    /// Those slots as a window is open, the simulation waits behind it.
    pub fn slots_open(&self) -> bool {
        self.slot_menu.is_some()
    }

    /// Open the in-game save/load window, remembering the pause state.
    fn open_slots(&mut self, saving: bool) {
        self.slot_pause_before = self.paused;
        self.paused = true;
        self.slot_menu = Some(SlotMenu {
            saving,
            summaries: std::array::from_fn(slot_summary),
            note: None,
        });
    }

    /// Close the window and put the simulation back as it was.
    fn close_slots(&mut self) {
        self.slot_menu = None;
        self.paused = self.slot_pause_before;
    }

    /// Write the world into one numbered slot.
    pub fn save_slot(&mut self, slot: usize) -> bool {
        if self.carried.is_some() {
            self.toast = Some((
                "Drop what you are carrying before saving.".to_string(),
                Instant::now(),
            ));
            return false;
        }
        match fs::write(slot_file(slot), self.world.save_text()) {
            Ok(()) => {
                self.toast = Some((format!("Saved slot {}.", slot + 1), Instant::now()));
                true
            }
            Err(error) => {
                self.toast = Some((format!("Could not save: {error}"), Instant::now()));
                false
            }
        }
    }

    /// Read one numbered slot back into the world.
    pub fn load_slot(&mut self, slot: usize) -> bool {
        let text = match fs::read_to_string(slot_file(slot)) {
            Ok(text) => text,
            Err(_) => {
                self.toast = Some((
                    format!("Slot {} is empty.", slot + 1),
                    Instant::now(),
                ));
                return false;
            }
        };
        match self.apply_save(&text, &format!("Slot {} loaded.", slot + 1)) {
            Ok(()) => true,
            Err(message) => {
                self.toast = Some((message, Instant::now()));
                false
            }
        }
    }

    /// A press inside the save/load window.
    fn slot_press(&mut self, x: i32, y: i32, button: Click) {
        let Some(saving) = self.slot_menu.as_ref().map(|menu| menu.saving) else {
            return;
        };
        if button == Click::Right || slot_cancel().contains(x, y) {
            self.close_slots();
            return;
        }
        for slot in 0..SAVE_SLOTS {
            if !slot_row(slot).contains(x, y) {
                continue;
            }
            if saving {
                if self.save_slot(slot) {
                    self.close_slots();
                }
            } else if self.load_slot(slot) {
                // A loaded world starts unpaused, whatever the window was
                // opened over; loading from the front end enters the realm.
                self.slot_menu = None;
                self.menu = None;
                return;
            }
            // Keep the refusal visible inside the window: the HUD's toast
            // sits behind it, and the front end has no toast strip at all.
            let note = self.toast.as_ref().map(|(note, _)| note.clone());
            if let Some(menu) = self.slot_menu.as_mut() {
                menu.note = note;
            }
            return;
        }
    }

    /// Replace the world with a save's, reattaching the level's script.
    fn apply_save(&mut self, text: &str, note: &str) -> Result<(), String> {
        let mut world = World::load_text(text)?;
        // The save carries flags and timers but no trigger nodes, so attach
        // the level's authored script again.
        if let Some(script) = self
            .maps
            .as_deref()
            .and_then(|dir| freedkii_level::load_part(dir, world.level, world.map_part).ok())
            .and_then(|level| level.script())
        {
            world.reattach_script(script);
        }
        self.world = world;
        // A loaded game skips the opening transition.
        self.world.script_state.transition_ended = true;
        self.accumulator = 0.0;
        self.paused = false;
        self.drag = None;
        self.group_select = false;
        self.possessed = None;
        self.possessed_spell = None;
        self.possessed_chuck = false;
        self.carried = None;
        self.centre_heart();
        self.subtitle = None;
        self.toast = Some((note.to_string(), Instant::now()));
        Ok(())
    }

    /// React to a character key; returns whether it was consumed.
    pub fn key(&mut self, key: &str) -> bool {
        self.key_with_modifiers(key, false, false)
    }

    /// Key handling with Shift and Ctrl held, for run, creep and Ctrl+G.
    pub fn key_with_modifiers(
        &mut self,
        key: &str,
        shift: bool,
        control: bool,
    ) -> bool {
        if self.showing_movie() {
            self.skip_movie();
            return true;
        }
        if self.slots_open() {
            // The window is modal; the window loop closes it on Escape.
            return true;
        }
        if self.menu_active() {
            // The title picture is the original's first screen: any key
            // opens the main menu over the hall.
            if let Some(menu) = self.menu.as_mut() {
                if menu.page == MenuPage::Title {
                    menu.page = MenuPage::Main;
                }
            }
            return true;
        }
        if self.showing_briefing() {
            self.begin_level();
            return true;
        }
        match key.to_ascii_lowercase().as_str() {
            "1" if self.possessed.is_some() => {
                self.select_possessed_spell(None);
            }
            "2" if self.possessed.is_some() => {
                self.select_possessed_spell(Some(0));
            }
            "3" if self.possessed.is_some() => {
                self.select_possessed_spell(Some(1));
            }
            "4" if self.possessed.is_some() => {
                self.select_possessed_spell(Some(2));
            }
            "5" if self.possessed.is_some() => {
                self.possessed_ability(true);
            }
            "6" if self.possessed.is_some() => {
                self.possessed_ability(false);
            }
            "7" if self.possessed.is_some() => {
                self.possessed_chuck = false;
                self.possessed_spell = None;
                self.group_select = !self.group_select;
                self.toast = Some((
                    if self.group_select {
                        "Group select: click creatures to add them. 7 ends selection.".to_string()
                    } else {
                        "Group selection ended.".to_string()
                    },
                    Instant::now(),
                ));
            }
            "escape" => {
                if self.temple_panel.take().is_none() {
                    return false;
                }
            }
            "1" => self.mode = Mode::Creatures,
            "2" => self.mode = Mode::Rooms,
            "3" => self.mode = Mode::Spells,
            "4" => self.mode = Mode::Workshop,
            "5" => self.mode = Mode::Sell,
            "6" => self.mode = Mode::Dig,
            "q" => self.cycle_selection(-1),
            "e" => self.cycle_selection(1),
            "p" => self.toggle_pause(),
            "v" => self.toggle_possession(),
            "h" => self.toggle_carry(),
            "b" => self.slap_hovered(),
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
            "z" => self.zoom_by(1),
            "x" => self.zoom_by(-1),
            "c" => self.centre_heart(),
            "w" => {
                if self.possessed.is_some() {
                    self.move_possessed_with(0, -1, shift, control);
                } else {
                    self.pan(0.0, -1.5);
                }
            }
            "a" => {
                if self.possessed.is_some() {
                    self.move_possessed_with(-1, 0, shift, control);
                } else {
                    self.pan(-1.5, 0.0);
                }
            }
            "s" => {
                if self.possessed.is_some() {
                    self.move_possessed_with(0, 1, shift, control);
                } else {
                    self.pan(0.0, 1.5);
                }
            }
            "d" => {
                if self.possessed.is_some() {
                    self.move_possessed_with(1, 0, shift, control);
                } else {
                    self.pan(1.5, 0.0);
                }
            }
            _ => return false,
        }
        true
    }

    // -----------------------------------------------------------------------
    // Drawing
    // -----------------------------------------------------------------------

    /// The spoken line, while its recording lasts, above the command bar.
    fn draw_subtitle(&self, canvas: &mut Canvas) {
        let Some((text, until)) = &self.subtitle else {
            return;
        };
        if Instant::now() >= *until {
            return;
        }
        let message = fit(text, 110);
        let width = ((message.chars().count() as i32 * 8) + 24).min(LOGICAL_W - 40);
        let x = (LOGICAL_W - width) / 2;
        let y = self.view_bottom() - 64;
        canvas.rect(x, y, width, 22, [12, 9, 7, 235]);
        canvas.hline(x, x + width - 1, y, GOLD_DARK);
        canvas.hline(x, x + width - 1, y + 21, GOLD_DARK);
        canvas.text_centred(LOGICAL_W / 2, y + 7, &message, 1, PARCHMENT);
    }

    fn draw(&self) -> Canvas {
        let mut canvas = Canvas::new(LOGICAL_W, LOGICAL_H);
        canvas.rect(0, 0, LOGICAL_W, LOGICAL_H, VOID);
        if self.showing_movie() {
            self.draw_movie(&mut canvas);
            return canvas;
        }
        if self.menu_active() {
            self.draw_menu(&mut canvas);
            if self.slots_open() {
                self.draw_slots(&mut canvas);
            }
            self.draw_pointer(&mut canvas);
            return canvas;
        }
        self.draw_world(&mut canvas);
        // The heart's red glow spills into the chamber around it.
        let (heart_x, heart_y) = self.tile_centre(self.world.heart_at.0, self.world.heart_at.1);
        canvas.light(heart_x, heart_y - 12, 150, [255, 128, 96, 255], 0.10);
        // Darken the top and bottom of the view so the dungeon sits inside
        // the interface instead of running flat into it.
        canvas.shade_band(true, self.view_top(), 44, [5, 4, 9, 255], 0.42);
        canvas.shade_band(false, self.view_bottom() - 52, 52, [5, 4, 9, 255], 0.42);
        // The script's widescreen view (action 38) gives the realm the whole
        // window: the interface strips make way for it.
        if !self.widescreen() {
            self.draw_top(&mut canvas);
            self.draw_bar(&mut canvas);
        }
        if let Some(at) = self.temple_panel {
            self.draw_temple(&mut canvas, at);
        }
        self.draw_subtitle(&mut canvas);
        if self.showing_briefing() {
            self.draw_briefing(&mut canvas);
        } else if let Some(outcome) = self.world.outcome {
            self.draw_overlay(&mut canvas, outcome);
        }
        if self.slots_open() {
            self.draw_slots(&mut canvas);
        }
        self.draw_pointer(&mut canvas);
        canvas
    }

    /// The original Hand of Evil, drawn where the window's cursor is.
    fn draw_pointer(&self, canvas: &mut Canvas) {
        let (Some((x, y)), Some(art)) = (self.pointer, self.art.as_ref()) else {
            return;
        };
        let held = match &self.carried {
            Some(Carried::Gold(_)) => art.cursor_gold.as_ref(),
            Some(Carried::Creature(_) | Carried::Prisoner(_)) => art.cursor_thing.as_ref(),
            None if self.mode == Mode::Dig => art.cursor_pick.as_ref(),
            None => art.cursor_idle.as_ref(),
        };
        // The shipped hands point up and to the left, so the fingertip sits a
        // little above the pointer itself. The original drew them over a
        // 640x480 frame; this one is twice that, so the hand is doubled.
        if let Some(held) = held {
            canvas.sprite(held, x - 8, y - 32, 2);
        }
    }

    /// The temple's recipe panel: every combination the realm accepts and
    /// what it pays, opened by clicking a temple tile.
    fn draw_temple(&self, canvas: &mut Canvas, at: (i32, i32)) {
        let lines = temple_recipe_lines(&self.world);
        let panel = temple_panel_rect(lines.len());
        canvas.blend_rect(0, 0, LOGICAL_W, LOGICAL_H, [0, 0, 0, 150]);
        canvas.rect(panel.x, panel.y, panel.w, panel.h, [14, 10, 8, 245]);
        canvas.frame_rect(panel.x, panel.y, panel.w, panel.h, 2, GOLD_DARK);
        let art = self.art.as_ref();
        canvas.text_auto_centred(
            art.and_then(|art| art.font_heading.as_ref()),
            panel.x + panel.w / 2,
            panel.y + 18,
            "TEMPLE",
            2,
            GOLD,
        );
        canvas.text(
            panel.x + 24,
            panel.y + 52,
            &format!("TEMPLE AT ({}, {})", at.0, at.1),
            1,
            DIM,
        );
        let offerings = self.world.temple_offerings();
        canvas.text(
            panel.x + 24,
            panel.y + 72,
            &format!(
                "{offerings} creature{} wait. Drop a creature on a temple tile to offer it.",
                if offerings == 1 { "" } else { "s" }
            ),
            1,
            PARCHMENT,
        );
        if lines.is_empty() {
            canvas.text(
                panel.x + 24,
                panel.y + 98,
                "This realm ships no temple recipes.",
                1,
                DIM,
            );
        } else {
            for (index, line) in lines.iter().enumerate() {
                canvas.text(
                    panel.x + 24,
                    panel.y + 98 + index as i32 * 18,
                    line,
                    1,
                    PARCHMENT,
                );
            }
        }
        let close = temple_close_rect(lines.len());
        canvas.rect(close.x, close.y, close.w, close.h, PANEL_DARK);
        canvas.frame_rect(close.x, close.y, close.w, close.h, 1, GOLD_DARK);
        canvas.text_auto_centred(
            art.and_then(|art| art.font_label.as_ref()),
            close.x + close.w / 2,
            close.y + 6,
            "CLOSE",
            2,
            PARCHMENT,
        );
    }

    /// The in-game save/load window: six numbered slots over the paused
    /// dungeon, each showing the realm and tick its file records.
    fn draw_slots(&self, canvas: &mut Canvas) {
        let Some(slots) = self.slot_menu.as_ref() else {
            return;
        };
        canvas.blend_rect(0, 0, LOGICAL_W, LOGICAL_H, [0, 0, 0, 150]);
        let panel = slot_panel();
        canvas.rect(panel.x, panel.y, panel.w, panel.h, [14, 10, 8, 245]);
        canvas.frame_rect(panel.x, panel.y, panel.w, panel.h, 2, GOLD_DARK);
        let art = self.art.as_ref();
        canvas.text_auto_centred(
            art.and_then(|art| art.font_heading.as_ref()),
            VIEW_CX,
            panel.y + 20,
            if slots.saving { "SAVE GAME" } else { "LOAD GAME" },
            2,
            GOLD,
        );
        for slot in 0..SAVE_SLOTS {
            let rect = slot_row(slot);
            let hovered = self
                .pointer
                .map(|(x, y)| rect.contains(x, y))
                .unwrap_or(false);
            canvas.rect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                if hovered { [38, 29, 20, 255] } else { PANEL_DARK },
            );
            canvas.frame_rect(rect.x, rect.y, rect.w, rect.h, 1, GOLD_DARK);
            canvas.text_auto(
                art.and_then(|art| art.font_label.as_ref()),
                rect.x + 12,
                rect.y + 8,
                &format!("SLOT {}", slot + 1),
                2,
                PARCHMENT,
            );
            let summary = slots.summaries[slot].as_deref().unwrap_or("EMPTY");
            canvas.text_auto(
                art.and_then(|art| art.font_small.as_ref()),
                rect.x + 150,
                rect.y + 13,
                summary,
                1,
                gold_or_dim(slots.summaries[slot].is_some()),
            );
        }
        let cancel = slot_cancel();
        canvas.rect(cancel.x, cancel.y, cancel.w, cancel.h, PANEL_DARK);
        canvas.frame_rect(cancel.x, cancel.y, cancel.w, cancel.h, 1, GOLD_DARK);
        canvas.text_auto_centred(
            art.and_then(|art| art.font_label.as_ref()),
            cancel.x + cancel.w / 2,
            cancel.y + 6,
            "CANCEL",
            2,
            PARCHMENT,
        );
        if let Some(note) = slots.note.as_deref() {
            canvas.text_auto(
                art.and_then(|art| art.font_small.as_ref()),
                panel.x + 24,
                panel.y + panel.h - 70,
                &fit(note, 88),
                1,
                RED,
            );
        }
        canvas.text_auto(
            art.and_then(|art| art.font_small.as_ref()),
            panel.x + 24,
            panel.y + panel.h - 44,
            "ESC OR RIGHT CLICK TO CANCEL",
            1,
            DIM,
        );
    }

    /// The front end: the shipped backdrop, logo and menu pages.
    fn draw_menu(&self, canvas: &mut Canvas) {
        canvas.rect(0, 0, LOGICAL_W, LOGICAL_H, [0, 0, 0, 255]);
        let art = self.art.as_ref();
        let page = self.menu.as_ref().map(|menu| menu.page);
        if page == Some(MenuPage::Title) {
            canvas.rect(0, 0, LOGICAL_W, LOGICAL_H, [0, 0, 0, 255]);
            if let Some(title) = art.and_then(|art| art.title_screen.as_ref()) {
                canvas.art(title, 0, 0, LOGICAL_W, LOGICAL_H);
            }
            let font = art.and_then(|art| art.font_label.as_ref());
            canvas.text_auto_centred_shadow(font, VIEW_CX, LOGICAL_H - 54, "PRESS ANY KEY", 2, PARCHMENT);
            return;
        }
        if let Some(floor) = art.and_then(|art| art.menu_floor.as_ref()) {
            canvas.art(floor, 0, 0, LOGICAL_W, LOGICAL_H);
        }
        if let Some(backdrop) = art.and_then(|art| art.backdrop.as_ref()) {
            canvas.art_alpha(backdrop, 0, 0, LOGICAL_W, LOGICAL_H);
        }
        // Darken whatever the front end ships so the menu reads over it.
        canvas.blend_rect(0, 0, LOGICAL_W, LOGICAL_H, [0, 0, 0, 70]);
        match page {
            Some(MenuPage::Main) => {
                if let Some(logo) = art.and_then(|art| art.logo.as_ref()) {
                    canvas.art(logo, VIEW_CX - 300, 54, 600, 168);
                }
                for index in 0..MENU_ITEMS.len() {
                    let rect = menu_button(index);
                    let hovered = self
                        .pointer
                        .map(|(x, y)| rect.contains(x, y))
                        .unwrap_or(false);
                    canvas.rect(rect.x, rect.y, rect.w, rect.h, PANEL_DARK);
                    // The front end's own frame, bright while the Hand is on
                    // it; the gold outline stays as the fallback and the
                    // label sits on either.
                    let frame = if hovered {
                        art.and_then(|art| art.big_button_sel.as_ref())
                    } else {
                        art.and_then(|art| art.big_button.as_ref())
                    };
                    match frame {
                        Some(frame) => canvas.art(frame, rect.x, rect.y, rect.w, rect.h),
                        None => canvas.frame_rect(rect.x, rect.y, rect.w, rect.h, 2, GOLD_DARK),
                    }
                    let text = menu_label(
                        index,
                        self.sound,
                        self.movies,
                        self.world.difficulty,
                    );
                    let label_font = art.and_then(|art| art.font_label.as_ref());
                    canvas.text_auto_centred_shadow(
                        label_font,
                        rect.x + rect.w / 2,
                        rect.y + 12,
                        &fit_width(label_font, &text, rect.w - 24),
                        2,
                        [252, 242, 218, 255],
                    );
                }
                canvas.text_auto_centred(
                    art.and_then(|art| art.font_small.as_ref()),
                    VIEW_CX,
                    LOGICAL_H - 34,
                    "TWENTY REALMS - ONE DUNGEON HEART",
                    1,
                    DIM,
                );
            }
            Some(MenuPage::Levels) => {
                if let Some(logo) = art.and_then(|art| art.logo.as_ref()) {
                    canvas.art(logo, VIEW_CX - 200, 14, 400, 150);
                }
                let heading = art.and_then(|art| art.font_label.as_ref());
                canvas.text_auto_centred_shadow(heading, VIEW_CX, 158, "CHOOSE A REALM", 2, GOLD);
                for level in 0..20u32 {
                    let rect = menu_cell(level);
                    canvas.rect(rect.x, rect.y, rect.w, rect.h, PANEL_DARK);
                    canvas.frame_rect(rect.x, rect.y, rect.w, rect.h, 1, GOLD_DARK);
                    let key = (level + 1).to_string();
                    if let Some(art) = art.and_then(|art| art.vignette(&key)) {
                        canvas.art(art, rect.x + 4, rect.y + 4, rect.w - 8, rect.h - 26);
                    }
                    canvas.text_auto_centred(
                        art.and_then(|art| art.font_small.as_ref()),
                        rect.x + rect.w / 2,
                        rect.y + rect.h - 22,
                        &format!("LEVEL {}", level + 1),
                        1,
                        gold_or_dim(art.and_then(|art| art.vignette(&key)).is_some()),
                    );
                }
            }
            Some(MenuPage::Map) => {
                if let Some(map) = art.and_then(|art| art.campaign_map.as_ref()) {
                    canvas.art(map, 0, 0, LOGICAL_W, LOGICAL_H);
                }
                for (level, marker, rect) in art.map(|art| art.markers.as_slice()).unwrap_or(&[]) {
                    canvas.art_alpha(marker, rect.x, rect.y, rect.w, rect.h);
                    let cx = rect.x + rect.w / 2;
                    let cy = rect.y + rect.h / 2 + 1;
                    canvas.circle(cx, cy, 12, [14, 10, 8, 225]);
                    canvas.ring(cx, cy, 12, 2, GOLD_DARK);
                    canvas.ring(cx - 1, cy - 1, 10, 1, [162, 128, 72, 255]);
                    canvas.text_auto_centred_shadow(
                        art.and_then(|art| art.font_label.as_ref()),
                        cx,
                        cy - 8,
                        &format!("{level}"),
                        2,
                        FLASH,
                    );
                }
            }
            Some(MenuPage::Maps) => {
                if let Some(logo) = art.and_then(|art| art.logo.as_ref()) {
                    canvas.art(logo, VIEW_CX - 200, 14, 400, 150);
                }
                let heading = art.and_then(|art| art.font_label.as_ref());
                canvas.text_auto_centred_shadow(heading, VIEW_CX, 158, "CHOOSE A MAP", 2, GOLD);
                let maps = self
                    .menu
                    .as_ref()
                    .map(|menu| menu.maps.as_slice())
                    .unwrap_or(&[]);
                if maps.is_empty() {
                    canvas.text_auto_centred(
                        art.and_then(|art| art.font_small.as_ref()),
                        VIEW_CX,
                        LOGICAL_H / 2,
                        "NO SHIPPED MAPS FOUND",
                        1,
                        DIM,
                    );
                }
                for (index, name) in maps.iter().enumerate() {
                    let rect = map_cell(index);
                    let hovered = self
                        .pointer
                        .map(|(x, y)| rect.contains(x, y))
                        .unwrap_or(false);
                    draw_plaque(canvas, rect, hovered);
                    canvas.text_auto_centred_shadow(
                        art.and_then(|art| art.font_small.as_ref()),
                        rect.x + rect.w / 2,
                        rect.y + 15,
                        &name.to_uppercase(),
                        1,
                        PARCHMENT,
                    );
                }
                canvas.text_auto_centred(
                    art.and_then(|art| art.font_small.as_ref()),
                    VIEW_CX,
                    LOGICAL_H - 34,
                    &format!("{} SHIPPED MAPS", maps.len()),
                    1,
                    DIM,
                );
            }
            Some(MenuPage::Title) | None => {}
        }
        if page != Some(MenuPage::Main) && page != Some(MenuPage::Title) {
            let rect = menu_back();
            draw_plaque(canvas, rect, true);
            canvas.text_auto_centred_shadow(
                art.and_then(|art| art.font_label.as_ref()),
                rect.x + rect.w / 2,
                rect.y + 9,
                "BACK",
                2,
                PARCHMENT,
            );
        }
    }

    /// The cutscene frame, letterboxed into the whole window.
    fn draw_movie(&self, canvas: &mut Canvas) {
        let Some(movie) = self.cutscene.as_ref() else {
            return;
        };
        if movie.width == 0 || movie.height == 0 {
            return;
        }
        let scale = (LOGICAL_W as f64 / movie.width as f64)
            .min(LOGICAL_H as f64 / movie.height as f64);
        let width = ((movie.width as f64 * scale).round() as i32).max(1);
        let height = ((movie.height as f64 * scale).round() as i32).max(1);
        let left = (LOGICAL_W - width) / 2;
        let top = (LOGICAL_H - height) / 2;
        for row in 0..height {
            for column in 0..width {
                let source_x = column * movie.width as i32 / width;
                let source_y = row * movie.height as i32 / height;
                canvas.put(
                    left + column,
                    top + row,
                    movie.pixel(source_x as usize, source_y as usize),
                );
            }
        }
        canvas.text_centred(LOGICAL_W / 2, LOGICAL_H - 20, "CLICK OR PRESS A KEY TO SKIP", 1, DIM);
    }

    /// Solid rock beyond the map edge, so a panned view never falls into a
    /// black void. The real tiles are painted over this later.
    fn draw_bedrock(&self, canvas: &mut Canvas) {
        let (top, height) = (self.view_top(), self.view_height());
        canvas.rect(0, top, LOGICAL_W, height, [19, 15, 12, 255]);
        let mut row = 0;
        let mut y = top + 6;
        while y < top + height {
            canvas.hline(0, LOGICAL_W - 1, y, [12, 9, 7, 255]);
            let offset = (row % 2) * 23;
            let mut x = -offset;
            while x < LOGICAL_W {
                canvas.line(x, y, x + 4, y + 13, [13, 10, 8, 255]);
                x += 46;
            }
            y += 14;
            row += 1;
        }
        for i in 0..110 {
            let n = hash(i * 17 + 3, i * 5 + 11);
            let px = (n % LOGICAL_W as u32) as i32;
            let py = top + ((n >> 9) % height as u32) as i32;
            let w = 6 + ((n >> 17) % 26) as i32;
            let h = 2 + ((n >> 23) % 5) as i32;
            let delta = if i % 2 == 0 { 5 } else { -4 };
            canvas.rect(px, py, w, h, shade([20, 15, 12, 255], delta));
        }
    }

    fn draw_world(&self, canvas: &mut Canvas) {
        let (half_w, half_h) = self.half_size();
        self.draw_bedrock(canvas);

        let (map_w, map_h) = (self.map_w(), self.map_h());
        for diagonal in 0..(map_w + map_h - 1) {
            let start = (diagonal - (map_h - 1)).max(0);
            let end = diagonal.min(map_w - 1);
            for x in start..=end {
                let y = diagonal - x;
                let (cx, cy) = self.tile_centre(x, y);
                if cx < -half_w * 3
                    || cx > LOGICAL_W + half_w * 3
                    || cy < self.view_top() - half_h * 5
                    || cy > self.view_bottom() + half_h * 5
                {
                    continue;
                }
                let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
                self.draw_tile(canvas, x, y, tile, cx, cy);
            }
        }

        // A wall the imps have started on carries its remaining shipped
        // health on the tile itself, so a tunnel's progress reads on the map.
        self.draw_wall_health(canvas);

        // Wall torches: warm points on rock next to open floor.
        for y in 0..map_h {
            for x in 0..map_w {
                let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
                if !matches!(tile, Tile::Rock | Tile::Gold | Tile::Gems) {
                    continue;
                }
                if hash(x, y) % 19 != 0 {
                    continue;
                }
                let lit = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| {
                    self.world
                        .grid
                        .get(x + dx, y + dy)
                        .map(|near| near.is_walkable())
                        .unwrap_or(false)
                });
                if !lit {
                    continue;
                }
                let (cx, cy) = self.tile_centre(x, y);
                let top = cy - self.tile_height(tile);
                match self.art.as_ref().and_then(|art| art.torch.as_ref()) {
                    Some(torch) => {
                        torch.draw_prop(
                            canvas,
                            cx,
                            top,
                            [206, 176, 132, 255],
                            half_w as f64 * 1.5,
                        );
                        canvas.light(
                            cx,
                            top - half_w / 2,
                            half_w,
                            [255, 178, 92, 255],
                            0.30,
                        );
                    }
                    None => draw_torch(canvas, cx, top - 2, half_w),
                }
            }
        }

        enum Actor<'a> {
            RoomObject(RoomObject),
            Gold(&'a GoldPile),
            PortalGem(&'a freedkii_core::PortalGem),
            Crate(&'a Crate),
            Trap(&'a Trap),
            Boulder(&'a RollingBoulder),
            Door(&'a Door),
            Prisoner(&'a Prisoner),
            Chicken(&'a freedkii_core::Chicken),
            Special(&'a PlacedSpecial),
            Spellbook(&'a PlacedSpellbook),
            Creature(&'a Creature),
            Hero(&'a Hero),
            Heart,
        }

        let mut actors: Vec<(i32, u8, Actor)> = Vec::new();
        for object in self.world.room_objects() {
            actors.push((object.at.0 + object.at.1, 0, Actor::RoomObject(object)));
        }
        for pile in &self.world.gold_piles {
            actors.push((pile.at.0 + pile.at.1, 0, Actor::Gold(pile)));
        }
        for gem in &self.world.portal_gems {
            actors.push((gem.at.0 + gem.at.1, 0, Actor::PortalGem(gem)));
        }
        for loose in &self.world.crates {
            actors.push((loose.at.0 + loose.at.1, 0, Actor::Crate(loose)));
        }
        for special in &self.world.specials {
            actors.push((special.at.0 + special.at.1, 0, Actor::Special(special)));
        }
        for book in &self.world.spellbooks {
            actors.push((book.at.0 + book.at.1, 0, Actor::Spellbook(book)));
        }
        for trap in &self.world.traps {
            actors.push((trap.at.0 + trap.at.1, 0, Actor::Trap(trap)));
        }
        for boulder in &self.world.rolling_boulders {
            actors.push((boulder.at.0 + boulder.at.1, 2, Actor::Boulder(boulder)));
        }
        for door in &self.world.doors {
            actors.push((door.at.0 + door.at.1, 1, Actor::Door(door)));
        }
                    for prisoner in &self.world.prisoners {
                actors.push((prisoner.at.0 + prisoner.at.1, 2, Actor::Prisoner(prisoner)));
            }
            for bird in &self.world.chickens {
                actors.push((bird.at.0 + bird.at.1, 2, Actor::Chicken(bird)));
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
                Actor::RoomObject(object) => {
                    let (half_w, half_h) = self.half_size();
                    let (base_x, base_y) =
                        self.tile_centre(object.at.0, object.at.1);
                    let ox = object.offset.0 as f64 / 4096.0;
                    let oy = object.offset.1 as f64 / 4096.0;
                    let cx = base_x + ((ox - oy) * half_w as f64).round() as i32;
                    let cy = base_y + ((ox + oy) * half_h as f64).round() as i32;
                    let special = matches!(
                        object.kind,
                        8 | 31..=34 | 35 | 66 | 70 | 75 | 80 | 95 | 109 | 111 | 116
                    );
                    if !special {
                        if let Some(mesh) =
                            self.art.as_ref().and_then(|art| art.furniture(object.room))
                        {
                            let height = room_furniture(object.room)
                                .map_or(1.5, |(_, height)| height);
                            draw_static(
                                canvas,
                                mesh,
                                cx,
                                cy + half_h,
                                shade(room_colour(object.room), 24),
                                half_w as f64 * height,
                            );
                            continue;
                        }
                    }
                    draw_room_object_prop(canvas, object, cx, cy, half_w);
                }
                Actor::Gold(pile) => {
                    let (cx, cy) = self.tile_centre(pile.at.0, pile.at.1);
                    let gold = [214, 176, 64, 255];
                    if let Some(mesh) = self.art.as_ref().and_then(|art| art.gold_pile.as_ref()) {
                        mesh.draw_prop(
                            canvas,
                            cx,
                            cy + half_w / 3,
                            gold,
                            half_w as f64 * 1.1,
                        );
                        continue;
                    }
                    canvas.ellipse(
                        cx,
                        cy + 5 * half_w / 15,
                        6 * half_w / 15,
                        2 * half_w / 15,
                        [92, 66, 24, 255],
                    );
                    canvas.ellipse(
                        cx,
                        cy + 4 * half_w / 15,
                        5 * half_w / 15,
                        2 * half_w / 15,
                        gold,
                    );
                    canvas.circle(
                        cx - 2 * half_w / 15,
                        cy + 2 * half_w / 15,
                        2 * half_w / 15,
                        shade(gold, 26),
                    );
                    canvas.circle(
                        cx + 2 * half_w / 15,
                        cy + 3 * half_w / 15,
                        2 * half_w / 15,
                        gold,
                    );
                }
                Actor::PortalGem(gem) => {
                    let (cx, cy) = self.tile_centre(gem.at.0, gem.at.1);
                    let deep = [22, 70, 84, 255];
                    let face = [92, 220, 214, 255];
                    let glint = [210, 255, 244, 255];
                    // A loose Portal Gem is an object, not a room prop: a
                    // faceted body with a small halo so it reads at tile scale.
                    canvas.ellipse(cx, cy + 6 * half_w / 15, 8 * half_w / 15, 3 * half_w / 15, [12, 32, 38, 255]);
                    canvas.diamond(cx, cy, 7 * half_w / 15, 9 * half_w / 15, deep);
                    canvas.diamond(cx, cy - half_w / 15, 5 * half_w / 15, 7 * half_w / 15, face);
                    canvas.diamond(cx - half_w / 15, cy - 2 * half_w / 15, 2 * half_w / 15, 3 * half_w / 15, glint);
                    canvas.ring(cx, cy - half_w / 15, 9 * half_w / 15, 1, [74, 164, 176, 255]);
                }
                Actor::Crate(loose) => {
                    let (cx, cy) = self.tile_centre(loose.at.0, loose.at.1);
                    let wood = [188, 136, 72, 255];
                    let dark = [96, 64, 32, 255];
                    canvas.diamond(cx, cy + half_w / 3, 7 * half_w / 15, 3 * half_w / 15, dark);
                    canvas.diamond(cx, cy, 6 * half_w / 15, 6 * half_w / 15, wood);
                    canvas.line(cx - 4 * half_w / 15, cy, cx + 4 * half_w / 15, cy, dark);
                }
                Actor::Trap(trap) => {
                    let (cx, cy) = self.tile_centre(trap.at.0, trap.at.1);
                    match self.art.as_ref().and_then(|art| art.trap_mesh(trap.kind)) {
                        Some(mesh) => mesh.draw_prop(
                            canvas,
                            cx,
                            cy + half_w / 3,
                            trap_colour(trap.kind),
                            half_w as f64 * 1.4,
                        ),
                        None => draw_trap(canvas, trap, cx, cy, half_w),
                    }
                }
                Actor::Boulder(boulder) => {
                    // The object walks between tile centres, so its drawn
                    // position is the tile centre plus the step it has taken
                    // toward the next tile (`RollingBoulder::step`, 1/4096 of
                    // a tile per unit).
                    let (x0, y0) = self.tile_centre(boulder.at.0, boulder.at.1);
                    let (x1, y1) = self.tile_centre(
                        boulder.at.0 + boulder.dir.0,
                        boulder.at.1 + boulder.dir.1,
                    );
                    let t = (boulder.step.max(0) as f64 / 4096.0).min(1.0);
                    let cx = x0 + ((x1 - x0) as f64 * t) as i32;
                    let cy = y0 + ((y1 - y0) as f64 * t) as i32;
                    let radius = (half_w as f64 * 0.42) as i32;
                    let stone = [104, 100, 96, 255];
                    canvas.ellipse(
                        cx,
                        cy + radius / 2,
                        radius,
                        radius / 3,
                        [24, 22, 20, 255],
                    );
                    canvas.circle(cx, cy, radius, stone);
                    canvas.circle(
                        cx - radius / 3,
                        cy - radius / 3,
                        (radius / 3).max(1),
                        shade(stone, 46),
                    );
                    // The wear it has taken out of 4000 darkens the rim.
                    let wear = (boulder.wear.max(0) as i64 * 360 / boulder.health.max(1) as i64)
                        .clamp(0, 360) as i32;
                    let rim = (70 - wear / 6).clamp(0, 255) as u8;
                    canvas.ring(cx, cy, radius, 1, [rim, 66, 62, 255]);
                }
                Actor::Door(door) => {
                    let (cx, cy) = self.tile_centre(door.at.0, door.at.1);
                    match self.art.as_ref().and_then(|art| art.door_mesh(door.kind)) {
                        Some(mesh) => {
                            // The `-Close` cycle's last frame is the shut pose; a
                            // door in the port is a standing obstacle, so it is
                            // drawn shut.
                            let frame = mesh.anim.frames.saturating_sub(1) as f32;
                            draw_mesh(
                                canvas,
                                mesh,
                                cx,
                                cy + half_w / 3,
                                door_colour(door.kind),
                                half_w as f64 * 1.9,
                                frame,
                            );
                            draw_door_health(canvas, door, cx, cy);
                        }
                        None => draw_door(canvas, door, cx, cy, half_w),
                    }
                }
                Actor::Prisoner(prisoner) => {
                    let (cx, cy) = self.tile_centre(prisoner.at.0, prisoner.at.1);
                    draw_unit(
                        canvas,
                        cx,
                        cy,
                        [168, 166, 176, 255],
                        6 * half_w / 15,
                        0,
                        0,
                        false,
                        half_w,
                    );
                }
                Actor::Chicken(bird) => {
                    let (cx, cy) = self.tile_centre(bird.at.0, bird.at.1);
                    let s = (half_w / 5).max(2);
                    canvas.diamond(cx, cy, s * 2, s * 2 + 1, [232, 222, 190, 255]);
                    canvas.circle(cx, cy - s - 1, s, [244, 236, 210, 255]);
                }
                Actor::Special(special) => {
                    let (cx, cy) = self.tile_centre(special.at.0, special.at.1);
                    draw_unit(
                        canvas,
                        cx,
                        cy,
                        [232, 206, 110, 255],
                        5 * half_w / 15,
                        0,
                        0,
                        false,
                        half_w,
                    );
                }
                Actor::Spellbook(book) => {
                    let (cx, cy) = self.tile_centre(book.at.0, book.at.1);
                    // A closed book lying on the floor: leather cover, pale
                    // page edge and a clasp, so it reads apart from a gold
                    // special.
                    let cover = [122, 66, 96, 255];
                    let page = [226, 214, 184, 255];
                    canvas.diamond(cx, cy + half_w / 3, 6 * half_w / 15, 2 * half_w / 15, [52, 30, 42, 255]);
                    canvas.rect(
                        cx - 5 * half_w / 15,
                        cy - 3 * half_w / 15,
                        10 * half_w / 15,
                        7 * half_w / 15,
                        cover,
                    );
                    canvas.rect(
                        cx - 5 * half_w / 15,
                        cy + 2 * half_w / 15,
                        10 * half_w / 15,
                        2 * half_w / 15,
                        page,
                    );
                    canvas.rect(
                        cx + 3 * half_w / 15,
                        cy - 2 * half_w / 15,
                        2 * half_w / 15,
                        4 * half_w / 15,
                        [214, 178, 96, 255],
                    );
                }
                Actor::Creature(creature) => {
                    let (cx, cy) = self.tile_centre(creature.at.0, creature.at.1);
                    // A rival Keeper's creature wears a red cast, so a
                    // dungeon's own army is never mistaken for the invader.
                    let rival = creature.is_rival(self.world.keeper_id());
                    let colour = if rival {
                        let base = creature_colour(creature.kind);
                        [
                            ((base[0] as u16 + 200) / 2) as u8,
                            ((base[1] as u16 + 20) / 3) as u8,
                            ((base[2] as u16 + 20) / 3) as u8,
                            255,
                        ]
                    } else {
                        creature_colour(creature.kind)
                    };
                    let radius = match creature.kind {
                        CreatureKind::Horny => 12,
                        CreatureKind::BileDemon => 11,
                        CreatureKind::BlackKnight | CreatureKind::DarkAngel => 10,
                        _ => 8,
                    } * half_w
                        / 15;
                    let mesh = CreatureKind::ALL
                        .iter()
                        .position(|kind| *kind == creature.kind)
                        .and_then(|index| self.art.as_ref()?.meshes.get(index)?.as_ref());
                    let sprite = self
                        .pack
                        .as_ref()
                        .and_then(|pack| pack.creature_art(creature.kind));
                    if let Some(art) = sprite {
                        canvas.sprite_standing(
                            art,
                            cx,
                            cy + 5 * half_w / 15,
                            (radius as f64 * 2.6) as i32,
                        );
                        if rival {
                            canvas.ring(cx, cy, radius + 4, 1, [230, 70, 60, 255]);
                        }
                        if creature.hp < creature.max_hp() {
                            let width = 10 * half_w / 15;
                            let y = cy + 9 * half_w / 15;
                            let filled = (width * 2) as f64
                                * (creature.hp as f64 / creature.max_hp().max(1) as f64)
                                    .clamp(0.0, 1.0);
                            canvas.rect(cx - width, y, width * 2, 2, [36, 20, 20, 255]);
                            canvas.rect(cx - width, y, filled as i32, 2, [96, 200, 96, 255]);
                        }
                    } else if let Some(mesh) = mesh {
                        draw_mesh(
                            canvas,
                            mesh,
                            cx,
                            cy,
                            colour,
                            radius as f64 * 2.6,
                            self.world.tick as f32 / 4.0,
                        );
                        if rival {
                            canvas.ring(cx, cy, radius + 4, 1, [230, 70, 60, 255]);
                        }
                        if creature.hp < creature.max_hp() {
                            let width = 10 * half_w / 15;
                            let y = cy + 9 * half_w / 15;
                            let filled = (width * 2) as f64
                                * (creature.hp as f64 / creature.max_hp().max(1) as f64)
                                    .clamp(0.0, 1.0);
                            canvas.rect(cx - width, y, width * 2, 2, [36, 20, 20, 255]);
                            canvas.rect(cx - width, y, filled as i32, 2, [96, 200, 96, 255]);
                        }
                    } else {
                        draw_unit(
                            canvas,
                            cx,
                            cy,
                            colour,
                            radius,
                            creature.hp,
                            creature.max_hp(),
                            false,
                            half_w,
                        );
                        decorate_creature(canvas, creature.kind, cx, cy + 5 * half_w / 15, radius);
                    }
                    if self.possessed == Some(creature.id) {
                        canvas.ring(cx, cy, radius + 5, 2, [255, 224, 142, 255]);
                    }
                    // The possessed party's followers wear a teal ring, the
                    // same colour as a loose Portal Gem, so the group reads
                    // apart from the gold possessed-leader ring.
                    if self.world.group.contains(&creature.id) {
                        canvas.ring(cx, cy, radius + 4, 1, [104, 226, 214, 255]);
                        canvas.put(cx, cy - radius - 7, [190, 255, 245, 255]);
                    }
                    // While group-select is armed, the creature under the
                    // cursor gets corner brackets; a click adds it.
                    if self.group_select
                        && !rival
                        && self.hover == Some(creature.at)
                        && self.possessed != Some(creature.id)
                    {
                        let colour = if (self.world.tick / 6) % 2 == 0 {
                            [255, 236, 160, 255]
                        } else {
                            [104, 226, 214, 255]
                        };
                        let r = radius + 6;
                        let arm = (r / 3).max(3);
                        for (sx, sy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
                            let x = cx + sx * r;
                            let y = cy - 3 + sy * r;
                            canvas.line(x, y, x - sx * arm, y, colour);
                            canvas.line(x, y, x, y - sy * arm, colour);
                        }
                    }
                    if !rival && self.world.health_flowers_visible() {
                        let top = cy - (radius as f64 * 2.7) as i32 - 4;
                        draw_health_flower(canvas, creature, cx, top, half_w);
                    }
                    if self
                        .world
                        .objective_kind(Subject::Creature(creature.id))
                        .is_some()
                    {
                        let top = cy - (radius as f64 * 2.9) as i32 - 20;
                        draw_objective_marker(canvas, cx, top, self.world.tick);
                    }
                }
                Actor::Hero(hero) => {
                    let (cx, cy) = self.tile_centre(hero.at.0, hero.at.1);
                    let colour = if hero.boss {
                        [250, 194, 84, 255]
                    } else if hero.enraged > 0 {
                        [246, 200, 84, 255]
                    } else if hero.kind == HeroKind::Chicken {
                        [246, 246, 232, 255]
                    } else {
                        [220, 222, 230, 255]
                    };
                    let radius = (if hero.boss { 11 } else { 8 }) * half_w / 15;
                    let mesh = self.art.as_ref().and_then(|art| {
                        if hero.kind == HeroKind::Chicken {
                            art.hero_meshes.get(HeroKind::ALL.len())
                        } else {
                            let index = HeroKind::ALL
                                .iter()
                                .position(|kind| *kind == hero.kind)?;
                            art.hero_meshes.get(index)
                        }
                        .and_then(|mesh| mesh.as_ref())
                    });
                    let sprite = self
                        .pack
                        .as_ref()
                        .and_then(|pack| pack.hero_art(hero.kind));
                    if let Some(art) = sprite {
                        canvas.sprite_standing(
                            art,
                            cx,
                            cy + 5 * half_w / 15,
                            (radius as f64 * 2.6) as i32,
                        );
                    } else if let Some(mesh) = mesh {
                        draw_mesh(
                            canvas,
                            mesh,
                            cx,
                            cy,
                            colour,
                            radius as f64 * 2.6,
                            self.world.tick as f32 / 4.0,
                        );
                    } else {
                        draw_unit(
                            canvas,
                            cx,
                            cy,
                            colour,
                            radius,
                            hero.hp,
                            hero.max_hp.max(1),
                            true,
                            half_w,
                        );
                    }
                    if hero.boss {
                        canvas.ring(cx, cy, 14 * half_w / 15, 2, GOLD);
                        canvas.diamond(cx, cy - 22, 3, 4, [224, 142, 250, 255]);
                        canvas.put(cx, cy - 22, [255, 240, 255, 255]);
                    }
                    if self.world.objective_kind(Subject::Hero(hero.id)).is_some() {
                        let top = cy - (radius as f64 * 2.9) as i32 - 12;
                        draw_objective_marker(canvas, cx, top, self.world.tick);
                    }
                }
                Actor::Heart => {
                    let (cx, cy) = self.tile_centre(self.world.heart_at.0, self.world.heart_at.1);
                    // The pack's heart is the whole chamber on one sprite, so
                    // it replaces the plug, the arch and the beating diamond
                    // together.  Without the pack the shipped matching meshes
                    // and the procedural heart still draw.
                    match self
                        .pack
                        .as_ref()
                        .and_then(|pack| pack.sprite("prop.heart"))
                    {
                        Some(art) => {
                            let height = (half_w as f64 * 4.2) as i32;
                            canvas.sprite_standing(art, cx, cy + half_h, height);
                        }
                        None => {
                            if let Some(art) = self.art.as_ref() {
                                if let Some(plug) = art.heart_plug.as_ref() {
                                    draw_static(
                                        canvas,
                                        plug,
                                        cx,
                                        cy + half_h,
                                        [140, 116, 108, 255],
                                        half_w as f64 * 0.85,
                                    );
                                }
                                if let Some(arch) = art.heart_arch.as_ref() {
                                    draw_static(
                                        canvas,
                                        arch,
                                        cx,
                                        cy + half_h,
                                        [168, 138, 128, 255],
                                        half_w as f64 * 2.4,
                                    );
                                }
                            }
                            draw_heart(canvas, cx, cy, self.world.tick, half_w);
                        }
                    }
                    if self
                        .world
                        .objective_kind(Subject::Player(self.world.keeper_id()))
                        .is_some()
                    {
                        draw_objective_marker(
                            canvas,
                            cx,
                            cy - 24 * half_w / 15,
                            self.world.tick,
                        );
                    }
                }
            }
        }

        // A rival's library step goes over that rival's heart, so the map and
        // the top bar name the same work.
        for (at, label) in self.rival_study_labels() {
            let (cx, cy) = self.tile_centre(at.0, at.1);
            let width = label.len() as i32 * 6;
            canvas.text(cx - width / 2, cy - 34 * half_w / 15, &label, 1, GOLD);
        }

        // An action point is a thing too, so its own chain's Make Objective
        // raises the same marker over the point's centre.
        for (subject, _) in self.world.objective_marks() {
            let Subject::ActionPoint(id) = subject else {
                continue;
            };
            let Some((start, end)) = self.world.script_action_point(*id) else {
                continue;
            };
            let (cx, cy) = self.tile_centre((start.0 + end.0) / 2, (start.1 + end.1) / 2);
            draw_objective_marker(canvas, cx, cy - 22 * half_w / 15, self.world.tick);
        }

        // Warm light from the heart and torches.
        let (heart_x, heart_y) = self.tile_centre(self.world.heart_at.0, self.world.heart_at.1);
        canvas.light(
            heart_x,
            heart_y - 10,
            120 * half_w / 15,
            [255, 118, 70, 255],
            0.42,
        );
        for y in 0..self.map_h() {
            for x in 0..self.map_w() {
                let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
                if !matches!(tile, Tile::Rock | Tile::Gold | Tile::Gems) || hash(x, y) % 19 != 0 {
                    continue;
                }
                let lit = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| {
                    self.world
                        .grid
                        .get(x + dx, y + dy)
                        .map(|near| near.is_walkable())
                        .unwrap_or(false)
                });
                if lit {
                    let (cx, cy) = self.tile_centre(x, y);
                    canvas.light(cx, cy - 10, 62 * half_w / 15, [255, 156, 72, 255], 0.5);
                }
            }
        }

        // A flashed action point pulses, as the original's tutorial does ("Tag
        // the flashing area"), so a trigger can point at a part of the map.
        // Only the perimeter is drawn: an authored point can cover thousands
        // of tiles.
        if let Some(script) = &self.world.script {
            let colour = if (self.world.tick / 8) % 2 == 0 {
                FLASH
            } else {
                GOLD
            };
            for id in &self.world.script_state.revealed {
                let Some((start, end)) = script.action_point(*id) else {
                    continue;
                };
                let (x0, x1) = (start.0.min(end.0), start.0.max(end.0));
                let (y0, y1) = (start.1.min(end.1), start.1.max(end.1));
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        if x != x0 && x != x1 && y != y0 && y != y1 {
                            continue;
                        }
                        let (cx, cy) = self.tile_centre(x, y);
                        if cx < -half_w * 3
                            || cx > LOGICAL_W + half_w * 3
                            || cy < self.view_top() - half_h * 5
                            || cy > self.view_bottom() + half_h * 5
                        {
                            continue;
                        }
                        let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
                        let top = cy - self.tile_height(tile);
                        canvas.outline_diamond(cx, top, half_w, half_h, colour);
                    }
                }
            }
        }

        // Tiles waiting for an imp carry a small gold marker, so a tagged
        // area stays visible after the drag ends.
        for (x, y) in &self.world.dig_orders {
            let (cx, cy) = self.tile_centre(*x, *y);
            let top = cy - self.tile_height(Tile::Rock);
            if cx < -half_w || cx > VIEW_W + half_w || top < self.view_top() - 40 {
                continue;
            }
            if top > self.view_bottom() + 40 {
                continue;
            }
            canvas.outline_diamond(cx, top, (half_w / 2).max(2), (half_h / 2).max(2), GOLD);
        }

        if let Some((x, y)) = self.hover {
            let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
            let (cx, cy) = self.tile_centre(x, y);
            let top = cy - self.tile_height(tile);
            let colour = if self.mode == Mode::Sell { RED } else { GOLD };
            canvas.outline_diamond(cx, top, half_w, half_h, colour);
        }

        if let Some((sx, sy)) = self.drag {
            let (ex, ey) = self.hover.unwrap_or((sx, sy));
            let left = sx.min(ex);
            let right = sx.max(ex);
            let top = sy.min(ey);
            let bottom = sy.max(ey);
            for y in top..=bottom {
                for x in left..=right {
                    let (cx, cy) = self.tile_centre(x, y);
                    canvas.outline_diamond(
                        cx,
                        cy - self.tile_height(Tile::Rock),
                        half_w,
                        half_h,
                        GOLD,
                    );
                }
            }
            let tiles = (right - left + 1) * (bottom - top + 1);
            let label = if self.mode == Mode::Dig {
                format!(
                    "TAG  {} X {}  {tiles} TILES",
                    right - left + 1,
                    bottom - top + 1
                )
            } else {
                let room = RoomKind::ALL[self.room_index.min(RoomKind::ALL.len() - 1)];
                format!(
                    "{}  {} X {}  {} GOLD",
                    room.name().to_ascii_uppercase(),
                    right - left + 1,
                    bottom - top + 1,
                    tiles as u32 * room.cost()
                )
            };
            canvas.text(14, self.view_bottom() - 22, &label, 1, GOLD);
        }

        for shot in &self.world.projectiles {
            let tx = shot.x >> 12;
            let ty = shot.y >> 12;
            let (cx, cy) = self.tile_centre(tx, ty);
            let colour = if shot.spell.heals() {
                GREEN
            } else if shot.spell.freezes() {
                [176, 224, 255, 255]
            } else {
                [248, 176, 82, 255]
            };
            canvas.circle(cx, cy - 14, 5, colour);
            canvas.circle(cx - 1, cy - 15, 2, [255, 244, 214, 255]);
        }

        if let Some(carried) = &self.carried {
            if let Some((x, y)) = self.hover {
                let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
                let (cx, cy) = self.tile_centre(x, y);
                let top = cy - self.tile_height(tile);
                canvas.outline_diamond(cx, top, half_w, half_h, GOLD);
                match carried {
                    Carried::Creature(creature) => draw_unit(
                        canvas,
                        cx,
                        cy - 42,
                        creature_colour(creature.kind),
                        9 * half_w / 15,
                        creature.hp,
                        creature.max_hp(),
                        false,
                        half_w,
                    ),
                    Carried::Prisoner(_prisoner) => draw_unit(
                        canvas,
                        cx,
                        cy - 30,
                        [168, 166, 176, 255],
                        6 * half_w / 15,
                        0,
                        0,
                        false,
                        half_w,
                    ),
                    Carried::Gold(amount) => {
                        canvas.ellipse(cx, cy - 10, 7 * half_w / 15, 3 * half_w / 15, GOLD);
                        canvas.text(cx - 12, cy - 26, &format!("{amount}"), 1, PARCHMENT);
                    }
                }
            }
        } else if let Some((x, y)) = self.hover {
            self.draw_tooltip(canvas, x, y);
        }
    }

    fn draw_tile(&self, canvas: &mut Canvas, x: i32, y: i32, tile: Tile, cx: i32, cy: i32) {
        let (half_w, half_h) = self.half_size();
        let base = base_colour(tile);
        // Patches of two-by-two tiles catch the same light, which breaks up
        // the tile-to-tile repetition, and a fine grain sits on top of it.
        let patch = (hash(x / 2, y / 2) % 9) as i32 - 4;
        let grain = (hash(x, y) % 9) as i32 - 4 + patch;
        let top_colour = shade(base, grain);
        let raised = self.tile_height(tile);

        // Rock walls use the engine's stone sheet; everything walkable uses
        // its earth sheet. Both are sampled in world space, so the grain runs
        // continuously across neighbouring tiles and over the side faces.
        let wall = matches!(tile, Tile::Rock | Tile::Gold | Tile::Gems);
        // Water and lava are drawn from their own colours and patterns; the
        // earth sheet would only muddy them.
        let wet = tile.is_hazard();
        // The generated pack draws one texture per tile; the retail sheets are
        // sampled in world space so their grain runs across neighbours.
        let pack_texture = self.pack.as_ref().and_then(|pack| pack.tile_art(tile));
        let texture = pack_texture.or_else(|| {
            self.art.as_ref().and_then(|art| {
                if wall {
                    art.rock.as_ref()
                } else if wet {
                    None
                } else {
                    art.ground.as_ref()
                }
            })
        });
        // Room textures are whole pictures and belong to one tile; rock and
        // ground textures run across the map so their slabs never repeat on a
        // tile-by-tile grid.
        let per_tile = pack_texture.is_some() && tile.room().is_some();
        let uv_scale = if per_tile {
            1.0
        } else if pack_texture.is_some() {
            0.5
        } else if wall {
            1.0 / 6.0
        } else {
            1.0 / 2.0
        };

        let top = cy - raised;
        if raised > 3 {
            let left_face = [
                (cx - half_w, top),
                (cx, top + half_h),
                (cx, top + half_h + raised),
                (cx - half_w, top + raised),
            ];
            let right_face = [
                (cx, top + half_h),
                (cx + half_w, top),
                (cx + half_w, top + raised),
                (cx, top + half_h + raised),
            ];
            match texture {
                Some(tex) => {
                    let height = raised as f64;
                    let (uvl, uvr) = if per_tile {
                        // A generated texture is drawn once per tile, so it
                        // starts at the tile's own corner instead of sampling
                        // world space and folding its middle at the seam.
                        (
                            [(0.0, 1.0), (1.0, 1.0), (1.0, 0.0), (0.0, 0.0)],
                            [(0.0, 1.0), (1.0, 1.0), (1.0, 0.0), (0.0, 0.0)],
                        )
                    } else {
                        (
                            face_uv(
                                [
                                    (x as f64 - 0.5, y as f64 + 0.5, 0.0),
                                    (x as f64 + 0.5, y as f64 + 0.5, 0.0),
                                    (x as f64 + 0.5, y as f64 + 0.5, -height),
                                    (x as f64 - 0.5, y as f64 + 0.5, -height),
                                ],
                                uv_scale,
                            ),
                            face_uv(
                                [
                                    (x as f64 + 0.5, y as f64 + 0.5, 0.0),
                                    (x as f64 + 0.5, y as f64 - 0.5, 0.0),
                                    (x as f64 + 0.5, y as f64 - 0.5, -height),
                                    (x as f64 + 0.5, y as f64 + 0.5, -height),
                                ],
                                uv_scale,
                            ),
                        )
                    };
                    canvas.textured_quad(&left_face, &uvl, tex, top_colour, -38);
                    canvas.textured_quad(&right_face, &uvr, tex, top_colour, -22);
                }
                None => {
                    canvas.poly(&left_face, shade(top_colour, -38));
                    canvas.poly(&right_face, shade(top_colour, -22));

                    // Masonry courses on the visible faces.
                    for step in 1..3 {
                        let t = step as f64 / 3.0;
                        let ly = top + (half_h as f64 * t) as i32;
                        let ly2 = ly + raised;
                        canvas.line(cx - half_w, ly, cx, ly + half_h, shade(top_colour, -44));
                        canvas.line(cx, ly, cx + half_w, ly2 - half_h, shade(top_colour, -30));
                    }
                }
            }
            if hash(x, y) % 4 == 0 {
                let seam = cx - half_w / 2;
                canvas.line(
                    seam,
                    top + half_h / 2,
                    seam,
                    top + half_h / 2 + raised,
                    shade(top_colour, -48),
                );
            }
        }

        let top_quad = [
            (cx - half_w, top),
            (cx, top - half_h),
            (cx + half_w, top),
            (cx, top + half_h),
        ];
        match texture {
            Some(tex) => {
                let uv = if per_tile {
                    [(0.0, 1.0), (0.0, 0.0), (1.0, 0.0), (1.0, 1.0)]
                } else {
                    face_uv(
                        [
                            (x as f64 - 0.5, y as f64 + 0.5, 0.0),
                            (x as f64 - 0.5, y as f64 - 0.5, 0.0),
                            (x as f64 + 0.5, y as f64 - 0.5, 0.0),
                            (x as f64 + 0.5, y as f64 + 0.5, 0.0),
                        ],
                        uv_scale,
                    )
                };
                canvas.textured_quad(&top_quad, &uv, tex, top_colour, 0);
            }
            None => {
                canvas.diamond(cx, top, half_w, half_h, top_colour);
                // Speckled stone.
                for i in 0..3 {
                    let n = hash(x * 13 + i, y * 7 - i);
                    let px = cx - half_w / 2 + (n % (half_w as u32).max(1)) as i32;
                    let py = top - half_h / 2 + ((n >> 8) % (half_h as u32).max(1)) as i32;
                    canvas.put(px, py, shade(top_colour, if i % 2 == 0 { 12 } else { -12 }));
                }
            }
        }
        canvas.line(cx - half_w, top, cx, top - half_h, shade(top_colour, 26));
        canvas.line(cx, top - half_h, cx + half_w, top, shade(top_colour, 18));
        canvas.line(cx - half_w, top, cx, top + half_h, shade(top_colour, -18));
        canvas.line(cx, top + half_h, cx + half_w, top, shade(top_colour, -24));
        if !wall {
            // One flagstone to a tile: a cut joint inside the tile edge keeps
            // the floor reading as laid stone instead of a stretched texture.
            canvas.outline_diamond(cx, top, half_w - 2, half_h - 1, shade(top_colour, -26));
            canvas.outline_diamond(cx, top, half_w - 3, half_h - 2, shade(top_colour, 10));
            let chips = hash(x * 5 + 1, y * 3 + 7) % 11;
            if chips == 0 {
                canvas.rect(cx - half_w / 4, top, 3, 1, shade(top_colour, -34));
                canvas.put(cx - half_w / 4 + 1, top + 1, shade(top_colour, -18));
            } else if chips == 1 {
                canvas.circle(cx + half_w / 3, top + 1, 2, shade(top_colour, -30));
                canvas.put(cx + half_w / 3 - 1, top, shade(top_colour, 14));
            }
        }

        // A raised neighbour to the east or south catches the light and
        // throws a soft band across the floor in front of it. Without this a
        // tunnel reads as a flat pattern rather than a space under stone.
        if !matches!(tile, Tile::Rock | Tile::Gold | Tile::Gems) {
            let wall_at = |dx: i32, dy: i32| {
                matches!(
                    self.world.grid.get(x + dx, y + dy),
                    Some(Tile::Rock) | Some(Tile::Gold) | Some(Tile::Gems)
                ) && self.tile_height(self.world.grid.get(x + dx, y + dy).unwrap_or(Tile::Rock)) > 2
            };
            let band = (half_w / 3).max(4);
            let shadow = [4, 3, 7, 255];
            if wall_at(1, 0) {
                let a = (cx + half_w, top);
                let b = (cx + half_w - band, top);
                let c = (cx - band / 2, top + half_h);
                let d = (cx, top + half_h);
                canvas.blend_triangle([a, b, c], shadow, 110);
                canvas.blend_triangle([a, c, d], shadow, 110);
            }
            if wall_at(0, 1) {
                let a = (cx - half_w, top);
                let b = (cx - half_w + band, top);
                let c = (cx + band / 2, top + half_h);
                let d = (cx, top + half_h);
                canvas.blend_triangle([a, b, c], shadow, 110);
                canvas.blend_triangle([a, c, d], shadow, 110);
            }
        }

        match tile {
            Tile::Gold | Tile::Gems => {
                let nugget = if tile == Tile::Gold {
                    [248, 210, 82, 255]
                } else {
                    [96, 232, 238, 255]
                };
                for i in 0..4 {
                    let n = hash(x * 7 + i, y * 11 - i);
                    let px = cx - half_w / 2 + (n % half_w.max(1) as u32) as i32;
                    let py = top - half_h / 2 + ((n >> 8) % half_h.max(1) as u32) as i32;
                    canvas.rect(px, py, 2, 2, nugget);
                }
            }
            Tile::Dirt | Tile::Floor => {
                if hash(x, y * 3) % 7 == 0 {
                    canvas.rect(
                        cx - half_w / 3,
                        top + 1,
                        half_w / 3,
                        2,
                        shade(top_colour, -18),
                    );
                }
            }
            Tile::Water => {
                let wave = hash(x * 5, y) % 7;
                canvas.line(
                    cx - half_w / 2,
                    top + 1 + wave as i32,
                    cx + half_w / 3,
                    top + 1 + wave as i32,
                    [104, 168, 220, 255],
                );
                canvas.line(
                    cx - half_w / 3,
                    top + 5 + wave as i32,
                    cx + half_w / 2,
                    top + 5 + wave as i32,
                    [64, 122, 180, 255],
                );
            }
            Tile::Lava => {
                let glow = hash(x * 3, y * 5) % 5;
                canvas.rect(
                    cx - half_w / 3 + glow as i32,
                    top - 1,
                    half_w / 3,
                    2,
                    [252, 172, 66, 255],
                );
                canvas.rect(
                    cx - 3,
                    top + 4,
                    half_w / 4,
                    2,
                    [236, 96, 32, 255],
                );
            }
            Tile::WoodenBridge | Tile::StoneBridge => {
                let plank = if tile == Tile::WoodenBridge {
                    [154, 112, 62, 255]
                } else {
                    [170, 170, 178, 255]
                };
                for i in 0..4 {
                    let px = cx - half_w + half_w / 2 * i + 2;
                    canvas.line(px, top - 1, px, top + 5, plank);
                }
            }
            Tile::HeroGate => {
                // The shipped gate is a stone arch over the tile.
                let mesh = self.art.as_ref().and_then(|art| art.hero_gate.as_ref());
                match mesh {
                    Some(mesh) => draw_static(
                        canvas,
                        mesh,
                        cx,
                        cy + half_h,
                        [202, 146, 255, 255],
                        (half_w * 4) as f64,
                    ),
                    None => {
                        canvas.outline_diamond(cx, top, half_w - 2, half_h - 1, [166, 104, 232, 255]);
                        canvas.diamond(cx, top, 5, 3, [202, 146, 255, 255]);
                    }
                }
            }
            Tile::Portal | Tile::ClaimedPortal => {
                let claimed = tile == Tile::ClaimedPortal;
                let colour = if claimed {
                    [112, 232, 178, 255]
                } else {
                    [226, 132, 246, 255]
                };
                let sprite = self
                    .pack
                    .as_ref()
                    .and_then(|pack| pack.sprite("prop.portal"));
                if let Some(art) = sprite {
                    let height = (half_w as f64 * 2.6) as i32;
                    canvas.sprite_standing(art, cx, cy + half_h, height);
                } else {
                    let mesh = self.art.as_ref().and_then(|art| art.portal.as_ref());
                    match mesh {
                        Some(mesh) => draw_static(
                            canvas,
                            mesh,
                            cx,
                            cy + half_h,
                            colour,
                            (half_w * 4) as f64,
                        ),
                        None => {
                            canvas.outline_diamond(cx, top, half_w - 2, half_h - 1, colour);
                            canvas.ring(cx, top, 6, 2, colour);
                            canvas.ring(cx, top, 3, 1, shade(colour, 38));
                            canvas.put(cx, top, [250, 240, 255, 255]);
                        }
                    }
                }
            }
            Tile::Heart => {
                canvas.outline_diamond(cx, top, half_w - 3, half_h - 2, [236, 116, 108, 255]);
            }
            _ => {}
        }

        if let Some(room) = tile.room() {
            canvas.outline_diamond(
                cx,
                top,
                half_w - 3,
                half_h - 2,
                shade(room_colour(room), 30),
            );
        }
    }

    fn draw_tooltip(&self, canvas: &mut Canvas, x: i32, y: i32) {
        let (cx, cy) = self.tile_centre(x, y);
        let name = if let Some(creature) = self
            .world
            .creatures
            .iter()
            .find(|creature| creature.at == (x, y))
        {
            format!(
                "{}  LV {}  {}/{} HP  {}",
                creature.kind.name().to_ascii_uppercase(),
                creature.level(),
                creature.hp.max(0),
                creature.max_hp(),
                creature.job.name().to_ascii_uppercase()
            )
        } else if let Some(hero) = self.world.heroes.iter().find(|hero| hero.at == (x, y)) {
            format!(
                "{}  {} HP",
                hero.kind.name().to_ascii_uppercase(),
                hero.hp.max(0)
            )
        } else {
            let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
            match tile.room() {
                Some(room) => room.name().to_ascii_uppercase(),
                None => freedkii_core::tile_name(tile).to_ascii_uppercase(),
            }
        };
        let text = fit(&name, 40);
        let width = text.chars().count() as i32 * 8 + 12;
        let height = 20;
        let mut tx = cx + 16;
        let mut ty = cy - 34;
        if tx + width > VIEW_W - 6 {
            tx = cx - width - 16;
        }
        if ty < VIEW_Y + 4 {
            ty = cy + 18;
        }
        tx = tx.clamp(4, VIEW_W - width - 4);
        ty = ty.clamp(VIEW_Y + 4, VIEW_Y + VIEW_H - height - 4);
        canvas.rect(tx, ty, width, height, [20, 15, 12, 255]);
        canvas.frame_rect(tx, ty, width, height, 1, GOLD_DARK);
        canvas.text(tx + 6, ty + 6, &text, 1, PARCHMENT);
    }

    /// A one-line HUD summary of the computer Keepers: what a living rival's
    /// library is studying, and which side felled a rival whose heart is
    /// rubble.
    ///
    /// The original keeps this on its Keeper screen; FreeDKII shows it under
    /// the human Keeper's own research total so a rival's library is visible
    /// while the realm is played. A fallen Keeper's killer is the word its
    /// heart stamped on `KilledByPlayerId` (the one trigger kind 47 reads),
    /// so the HUD and the script agree. A realm with no rival research and no
    /// fallen Keeper draws nothing.
    fn rival_status_line(&self) -> Option<String> {
        let mut parts = Vec::new();
        for rival in &self.world.rivals {
            if !rival.alive() {
                if let Some(attacker) = rival
                    .killed_by
                    .and_then(|killer| self.world.attacker_phrase(killer))
                {
                    parts.push(format!(
                        "{}: FELLED BY {}",
                        rival.name.to_ascii_uppercase(),
                        attacker.to_ascii_uppercase()
                    ));
                }
                continue;
            }
            let Some(step) = rival.research_target() else {
                continue;
            };
            let target = match step.target {
                ResearchTarget::Room(room) => room.name(),
                ResearchTarget::Creature(kind) => kind.name(),
                ResearchTarget::Spell(spell) => spell.name(),
                ResearchTarget::Trap(kind) => kind.name(),
            };
            parts.push(format!(
                "{}: {} {}%",
                rival.name.to_ascii_uppercase(),
                target.to_ascii_uppercase(),
                rival.research_percent()
            ));
        }
        if parts.is_empty() {
            None
        } else {
            Some(format!("RIVALS  {}", parts.join("   ")))
        }
    }

    /// What each living rival's library is studying, placed at its heart.
    ///
    /// The top bar carries the same line, but a player watching the dungeon
    /// needs to know which Keeper the text belongs to, so the map shows the
    /// label over that Keeper's own heart.
    fn rival_study_labels(&self) -> Vec<((i32, i32), String)> {
        let mut labels = Vec::new();
        for rival in &self.world.rivals {
            if !rival.alive() {
                continue;
            }
            let Some(step) = rival.research_target() else {
                continue;
            };
            let target = match step.target {
                ResearchTarget::Room(room) => room.name(),
                ResearchTarget::Creature(kind) => kind.name(),
                ResearchTarget::Spell(spell) => spell.name(),
                ResearchTarget::Trap(kind) => kind.name(),
            };
            labels.push((
                rival.heart_at,
                format!(
                    "{}: {} {}%",
                    rival.name.to_ascii_uppercase(),
                    target.to_ascii_uppercase(),
                    rival.research_percent()
                ),
            ));
        }
        labels
    }

    fn draw_top(&self, canvas: &mut Canvas) {
        let font = self.art.as_ref().and_then(|art| art.font_small.as_ref());

        // A band of dressed stone under a brass rail.
        canvas.vgrad(0, 0, LOGICAL_W, TOP_H, [43, 34, 26, 255], [20, 15, 12, 255]);
        canvas.rect(0, 0, LOGICAL_W, 1, [9, 7, 5, 255]);
        for index in 0..14 {
            let x = 30 + index * 96;
            canvas.rect(x, 1, 1, TOP_H - 4, [31, 24, 19, 255]);
            canvas.rect(x + 1, 1, 1, TOP_H - 4, [50, 40, 31, 255]);
        }
        canvas.rect(0, TOP_H - 4, LOGICAL_W, 1, [86, 68, 46, 255]);
        canvas.rect(0, TOP_H - 3, LOGICAL_W, 2, GOLD_DARK);
        canvas.rect(0, TOP_H - 1, LOGICAL_W, 1, [10, 8, 6, 255]);

        // Heart orb, in its own recessed cell.
        draw_recess(canvas, Rect::new(8, 5, 120, 37), [32, 20, 18, 255]);
        let fraction = (self.world.heart_hp.max(0) as f64 / self.world.heart_max.max(1) as f64)
            .clamp(0.0, 1.0);
        canvas.circle(29, 24, 16, [40, 10, 10, 255]);
        canvas.ring(29, 24, 16, 2, [96, 24, 22, 255]);
        canvas.circle(
            29,
            24,
            12,
            [110 + (fraction * 110.0) as u8, 26, 26, 255],
        );
        canvas.circle(26, 21, 8, [150 + (fraction * 80.0) as u8, 50, 44, 255]);
        canvas.circle(24, 19, 3, [246, 170, 150, 255]);
        canvas.ring(29, 24, 17, 1, GOLD_DARK);
        canvas.text_auto(
            font,
            50,
            7,
            &format!("{}/{}", self.world.heart_hp.max(0), self.world.heart_max),
            1,
            PARCHMENT,
        );
        canvas.text_auto(font, 50, 21, "HEART", 1, DIM);

        let resource = |canvas: &mut Canvas, x: i32, value: String, label: &str, kind: u8| {
            draw_recess(canvas, Rect::new(x, 5, 104, 37), [26, 21, 17, 255]);
            draw_resource_icon(canvas, x + 20, 24, kind);
            canvas.text_auto(font, x + 36, 7, &value, 1, PARCHMENT);
            canvas.text_auto(font, x + 36, 21, label, 1, DIM);
        };
        resource(canvas, 138, self.world.gold.to_string(), "GOLD", 0);
        resource(canvas, 248, self.world.mana.to_string(), "MANA", 1);
        resource(canvas, 358, self.world.research.to_string(), "RESEARCH", 2);
        resource(canvas, 468, self.world.score.to_string(), "SCORE", 3);

        // What the computer Keepers are doing, beside the human Keeper's own
        // research total. It sits above the log line in the same cell, so a
        // rival's news and the last log line never share a row.
        if let Some(line) = self.rival_status_line() {
            canvas.text_auto(font, 584, 4, &fit(&line, 44), 1, DIM);
        }

        let message = if self.group_select {
            "GROUP SELECT: click a creature to add it; right-click sends them; Ctrl+G releases."
                .to_string()
        } else {
            self.toast
                .as_ref()
                .map(|(message, _)| message.clone())
                .or_else(|| self.world.log.last().cloned())
                .unwrap_or_else(|| "Your dungeon awaits.".to_string())
        };
        canvas.text_auto_centred(
            font,
            850,
            17,
            &fit(&message, 38),
            1,
            if self.toast.is_some() { [238, 128, 112, 255] } else { PARCHMENT },
        );
        canvas.rect(584, 34, 532, 1, [58, 46, 34, 255]);

        let right = 1222;
        canvas.text_auto_right(
            font,
            right,
            5,
            &format!(
                "LEVEL {}/{}   GEMS {}/{}",
                self.world.level + 1,
                freedkii_core::CAMPAIGN_LEVELS,
                self.world.portal_gems(),
                freedkii_core::CAMPAIGN_LEVELS
            ),
            1,
            PARCHMENT,
        );
        canvas.text_auto_right(
            font,
            right,
            19,
            &self.world.realm_name().to_ascii_uppercase(),
            1,
            [196, 168, 120, 255],
        );
        if let Some(left) = self.world.slaps_left() {
            canvas.text_auto_right(font, right, 33, &format!("SLAPS LEFT {left}"), 1, GOLD);
        }

        let rect = Rect::new(1234, 6, 40, 36);
        draw_plaque(canvas, rect, false);
        draw_mode_icon(canvas, self.mode, rect.x + 20, rect.y + 17, GOLD);
    }

    fn draw_bar(&self, canvas: &mut Canvas) {
        let font = self.art.as_ref().and_then(|art| art.font_small.as_ref());
        let y = TOP_H + VIEW_H;
        // Cavern wall behind the controls, lit from above.
        canvas.vgrad(0, y, LOGICAL_W, BOTTOM_H, [48, 38, 29, 255], [22, 17, 13, 255]);
        canvas.rect(0, y, LOGICAL_W, 1, [110, 88, 58, 255]);
        canvas.rect(0, y + 1, LOGICAL_W, 2, GOLD_DARK);
        canvas.rect(0, y + 3, LOGICAL_W, 2, [12, 9, 7, 255]);
        // Rough courses of stone, kept faint so they texture the bar rather
        // than compete with the icons on it.
        let mut row = 0;
        let mut by = y + 16;
        while by < y + BOTTOM_H {
            canvas.rect(0, by, LOGICAL_W, 1, [30, 23, 18, 255]);
            let offset = (row % 2) * 34;
            let mut bx = -offset;
            while bx < LOGICAL_W {
                canvas.rect(bx, by - 12, 1, 12, [28, 22, 17, 255]);
                bx += 68;
            }
            by += 14;
            row += 1;
        }
        // The minimap sits in a carved alcove.
        let map = minimap_rect();
        canvas.circle(
            map.x + map.w / 2,
            map.y + map.h / 2,
            map.w / 2 + 6,
            [12, 9, 7, 255],
        );
        self.draw_minimap(canvas);

        // A button the script flashed pulses, so the player can find the tab
        // and the entry the objective is talking about.
        let flash = if (self.world.tick / 8) % 2 == 0 {
            FLASH
        } else {
            GOLD
        };
        let flashed = self.flashed_palette();

        for (index, mode) in Mode::TABS.iter().enumerate() {
            let rect = mode_rect(index);
            let selected = self.mode == *mode;
            draw_plaque(canvas, rect, selected);
            if selected {
                canvas.frame_rect(rect.x + 1, rect.y + 1, rect.w - 2, rect.h - 2, 1, GOLD_DARK);
            }
            match self.pack.as_ref().and_then(|pack| pack.tab_icon(*mode)) {
                Some(art) => canvas.art(art, rect.x + 6, rect.y + 1, 24, 22),
                None => draw_mode_icon(
                    canvas,
                    *mode,
                    rect.x + 17,
                    rect.y + 12,
                    if selected { PARCHMENT } else { DIM },
                ),
            }
            canvas.text_auto(
                font,
                rect.x + 32,
                rect.y + 5,
                mode.name(),
                1,
                if selected { PARCHMENT } else { DIM },
            );
            if flashed.map(|(flash_mode, _)| flash_mode) == Some(*mode) {
                canvas.frame_rect(rect.x, rect.y, rect.w, rect.h, 2, flash);
            }
        }

        let selected_index = match self.mode {
            Mode::Rooms => Some(self.room_index),
            Mode::Creatures => Some(self.creature_index),
            Mode::Spells => Some(self.spell_index),
            Mode::Workshop => Some(self.workshop_index),
            _ => None,
        };
        let names: Vec<String> = match self.mode {
            Mode::Rooms => RoomKind::ALL
                .iter()
                .map(|room| room.name().to_ascii_uppercase())
                .collect(),
            Mode::Creatures => CreatureKind::ALL
                .iter()
                .map(|kind| kind.name().to_ascii_uppercase())
                .collect(),
            Mode::Spells => Spell::ALL
                .iter()
                .map(|spell| spell.name().to_ascii_uppercase())
                .collect(),
            Mode::Workshop => TrapKind::ALL
                .iter()
                .map(|trap| trap.name().to_ascii_uppercase())
                .chain(
                    DoorKind::ALL
                        .iter()
                        .map(|door| door.name().to_ascii_uppercase()),
                )
                .collect(),
            _ => Vec::new(),
        };
        for index in 0..self.palette_len() {
            let rect = palette_rect(index);
            let chosen = selected_index == Some(index);
            let lines = palette_lines(&names[index]);
            let two_lines = lines.len() == 2;
            // An object the realm has not opened yet stays visible but
            // greyed, so the player can see it exists without being able to
            // build or cast it.
            let open = self.palette_open(index);
            draw_recess(
                canvas,
                rect,
                if chosen {
                    [74, 54, 28, 255]
                } else if open {
                    [34, 27, 21, 255]
                } else {
                    [22, 18, 15, 255]
                },
            );
            if chosen {
                canvas.frame_rect(rect.x, rect.y, rect.w, rect.h, 1, GOLD);
                canvas.frame_rect(rect.x + 1, rect.y + 1, rect.w - 2, rect.h - 2, 1, GOLD_DARK);
            }
            let icon = self
                .pack
                .as_ref()
                .and_then(|pack| pack.icon(self.mode, index))
                .or_else(|| self.art.as_ref().and_then(|art| art.icon(self.mode, index)));
            if let Some(art) = icon {
                let height = if two_lines { 30 } else { 40 };
                canvas.art(art, rect.x + 4, rect.y + 2, rect.w - 8, height);
            } else {
                match self.mode {
                    Mode::Rooms => draw_room_icon(
                        canvas,
                        RoomKind::ALL[index],
                        rect.x + rect.w / 2,
                        rect.y + 18,
                    ),
                    Mode::Creatures => draw_creature_icon(
                        canvas,
                        CreatureKind::ALL[index],
                        rect.x + rect.w / 2,
                        rect.y + 18,
                    ),
                    Mode::Spells => {
                        draw_spell_icon(canvas, Spell::ALL[index], rect.x + rect.w / 2, rect.y + 18)
                    }
                    Mode::Workshop => {
                        if index < TrapKind::ALL.len() {
                            draw_trap_icon(
                                canvas,
                                TrapKind::ALL[index],
                                rect.x + rect.w / 2,
                                rect.y + 18,
                            );
                        } else {
                            draw_door_icon(
                                canvas,
                                DoorKind::ALL[index - TrapKind::ALL.len()],
                                rect.x + rect.w / 2,
                                rect.y + 18,
                            );
                        }
                    }
                    _ => {}
                }
            }
            let label_colour = if chosen {
                [255, 236, 190, 255]
            } else if open {
                DIM
            } else {
                [108, 78, 72, 255]
            };
            let first = if two_lines { rect.y + 33 } else { rect.y + 45 };
            for (line, text) in lines.iter().enumerate() {
                let y = first + line as i32 * 9;
                canvas.text_auto_centred(
                    font,
                    rect.x + rect.w / 2,
                    y,
                    text,
                    1,
                    label_colour,
                );
            }
            // A researchable slot carries the library's progress along its
            // bottom edge, like the original's studying icon.
            if let Some(position) = self
                .palette_target(index)
                .and_then(|target| self.world.research_queue_position(target))
            {
                let track = rect.w - 8;
                let done = if position == 1 {
                    track * self.world.research_percent() as i32 / 100
                } else {
                    0
                };
                canvas.rect(rect.x + 4, rect.y + rect.h - 5, track, 3, [46, 40, 34, 255]);
                if done > 0 {
                    canvas.rect(rect.x + 4, rect.y + rect.h - 5, done, 3, GOLD);
                }
            }
            if flashed == Some((self.mode, index)) {
                canvas.frame_rect(rect.x, rect.y, rect.w, rect.h, 2, flash);
            }
        }

        self.draw_details(canvas);

        let control = |canvas: &mut Canvas, rect: Rect, label: &str, active: bool| {
            draw_plaque(canvas, rect, active);
            canvas.text_auto_centred(
                font,
                rect.x + rect.w / 2,
                rect.y + rect.h / 2 - 6,
                label,
                1,
                PARCHMENT,
            );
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
        control(canvas, save_rect(), "SAVE", false);
        control(canvas, load_rect(), "LOAD", false);
        control(canvas, restart_rect(), "RESTART", false);
    }

    /// The number drawn on a wall that has been hit: its remaining shipped
    /// health, or nothing while the wall is whole. A wall losing health is
    /// exactly one an imp is working on, so the label marks work in progress.
    fn wall_health_label(&self, x: i32, y: i32) -> Option<String> {
        let tile = self.world.grid.get(x, y)?;
        if !matches!(tile, Tile::Rock | Tile::Gold | Tile::Gems) {
            return None;
        }
        let hp = self.world.grid.wall(x, y)?;
        let max = freedkii_core::wall_max_for_code(self.world.grid.terrain_code(x, y));
        if max == 0 || hp == 0 || hp >= max {
            return None;
        }
        Some(hp.to_string())
    }

    /// Draw each damaged wall's health over its top face.
    fn draw_wall_health(&self, canvas: &mut Canvas) {
        let (half_w, half_h) = self.half_size();
        for y in 0..self.map_h() {
            for x in 0..self.map_w() {
                let Some(label) = self.wall_health_label(x, y) else {
                    continue;
                };
                let (cx, cy) = self.tile_centre(x, y);
                let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
                let top = cy - self.tile_height(tile);
                if cx < -half_w * 2
                    || cx > LOGICAL_W + half_w * 2
                    || top < self.view_top() - half_h * 3
                    || top > self.view_bottom() + half_h * 3
                {
                    continue;
                }
                let width = label.chars().count() as i32 * 8;
                canvas.rect(
                    cx - width / 2 - 2,
                    top - 6,
                    width + 4,
                    10,
                    [18, 14, 10, 200],
                );
                canvas.text_centred(cx, top - 5, &label, 1, PARCHMENT);
            }
        }
    }

    /// The Dig tool's details line. Hovering a diggable tile names the wall
    /// and its remaining shipped health, so a tunnel's progress is visible
    /// while the imps work it; other tiles keep the plain instruction.
    fn dig_detail(&self) -> String {
        const HINT: &str = "Click rock, gold or gems to send imps.";
        let Some((x, y)) = self.hover else {
            return HINT.to_string();
        };
        let Some(tile) = self.world.grid.get(x, y) else {
            return HINT.to_string();
        };
        if !matches!(tile, Tile::Rock | Tile::Gold | Tile::Gems) {
            return HINT.to_string();
        }
        let label = match tile {
            Tile::Gold => "GOLD",
            Tile::Gems => "GEMS",
            _ => "ROCK",
        };
        let hp = self.world.grid.wall(x, y).unwrap_or(0);
        let max = freedkii_core::wall_max_for_code(self.world.grid.terrain_code(x, y));
        if max == 0 {
            return format!("{label} WALL  CLICK TO DIG");
        }
        format!("{label} {hp}/{max} WALL  CLICK TO DIG")
    }

    fn draw_details(&self, canvas: &mut Canvas) {
        let font = self.art.as_ref().and_then(|art| art.font_small.as_ref());
        draw_plaque(canvas, Rect::new(938, 592, 334, 78), false);
        if let Some(carried) = &self.carried {
            match carried {
                Carried::Creature(creature) => {
                    canvas.text_auto(
                        font,
                        950,
                        598,
                        &fit_width(font, &format!(
                                "CARRYING {}  LV {}",
                                creature.kind.name().to_ascii_uppercase(),
                                creature.level()
                            ), 314),
                        1,
                        GOLD,
                    );
                    canvas.text_auto(
                        font,
                        950,
                        614,
                        &format!(
                            "{} HP  {}  HUNGER {}  FATIGUE {}",
                            creature.hp.max(0),
                            creature.job.name().to_ascii_uppercase(),
                            creature.hunger,
                            creature.fatigue
                        ),
                        1,
                        PARCHMENT,
                    );
                }
                Carried::Prisoner(prisoner) => {
                    canvas.text_auto(
                        font,
                        950,
                        598,
                        &format!(
                            "CARRYING CAPTIVE {}",
                            prisoner.kind.name().to_ascii_uppercase()
                        ),
                        1,
                        GOLD,
                    );
                    canvas.text_auto(
                        font,
                        950, 614, "DROP IT IN THE TEMPLE TO OFFER IT", 1, DIM);
                }
                Carried::Gold(amount) => {
                    canvas.text_auto(
                        font,
                        950, 598, &format!("CARRYING {amount} GOLD"), 1, GOLD);
                    canvas.text_auto(
                        font,
                        950, 614, "THE HAND OF EVIL HOLDS A PILE", 1, DIM);
                }
            }
            canvas.text_auto(
                        font,
                        950, 632, "CLICK A FLOOR TILE TO DROP", 1, DIM);
            canvas.text_auto(
                        font,
                        950, 648, "H OR CLICK TO DROP", 1, DIM);
            return;
        }
        if let Some(id) = self.possessed {
            if let Some(creature) = self
                .world
                .creatures
                .iter()
                .find(|creature| creature.id == id)
            {
                canvas.text_auto(
                        font,
                        950,
                    598,
                    &fit_width(font, &format!(
                            "POSSESSING {}  LV {}",
                            creature.kind.name().to_ascii_uppercase(),
                            creature.level()
                        ), 314),
                    1,
                    GOLD,
                );
                canvas.text_auto(
                        font,
                        950,
                    614,
                    &format!(
                        "{} HP  {}  HUNGER {}  FATIGUE {}",
                        creature.hp.max(0),
                        creature.job.name().to_ascii_uppercase(),
                        creature.hunger,
                        creature.fatigue
                    ),
                    1,
                    PARCHMENT,
                );
                canvas.text_auto(
                        font,
                        950, 632, "WASD MOVE   CLICK ATTACK", 1, DIM);
                canvas.text_auto(
                        font,
                        950, 648, "V OR ESC RELEASE", 1, DIM);
                return;
            }
        }
        let (title, detail) = match self.mode {
            Mode::Rooms => {
                let room = RoomKind::ALL[self.room_index.min(RoomKind::ALL.len() - 1)];
                let open = self.world.room_available(room);
                (
                    format!(
                        "{}  {} GOLD/TILE{}",
                        room.name().to_ascii_uppercase(),
                        room.cost(),
                        if open {
                            String::new()
                        } else {
                            self.withheld(ResearchTarget::Room(room))
                        }
                    ),
                    room.effect().to_string(),
                )
            }
            Mode::Creatures => {
                let kind = CreatureKind::ALL[self.creature_index.min(CreatureKind::ALL.len() - 1)];
                (
                    format!(
                        "{}  {} MANA{}",
                        kind.name().to_ascii_uppercase(),
                        kind.mana_cost(),
                        match self
                            .world
                            .research_queue_position(ResearchTarget::Creature(kind))
                        {
                            Some(1) => {
                                format!("  PORTAL RESEARCH {}%", self.world.research_percent())
                            }
                            Some(_) => "  PORTAL RESEARCH QUEUED".to_string(),
                            None => String::new(),
                        }
                    ),
                    format!(
                        "{} HP   {} DAMAGE   WAGE {}   TIER {}",
                        kind.base_hp(),
                        kind.base_damage(),
                        kind.pay(),
                        kind.research_tier()
                    ),
                )
            }
            Mode::Spells => {
                let spell = Spell::ALL[self.spell_index.min(Spell::ALL.len() - 1)];
                (
                    format!(
                        "{}  {} MANA{}",
                        spell.name().to_ascii_uppercase(),
                        spell.cost(),
                        if self.world.spell_available(spell) {
                            String::new()
                        } else {
                            self.withheld(ResearchTarget::Spell(spell))
                        }
                    ),
                    spell.effect().to_string(),
                )
            }
            Mode::Workshop => {
                if self.workshop_index < TrapKind::ALL.len() {
                    let trap = TrapKind::ALL[self.workshop_index.min(TrapKind::ALL.len() - 1)];
                    (
                        format!(
                            "{}  {} GOLD{}",
                            trap.name().to_ascii_uppercase(),
                            trap.cost(),
                            if self.world.trap_available(trap) {
                                String::new()
                            } else {
                                self.withheld(ResearchTarget::Trap(trap))
                            }
                        ),
                        format!(
                            "{}s recharge   needs a workshop",
                            trap.recharge_seconds()
                        ),
                    )
                } else {
                    let index =
                        (self.workshop_index - TrapKind::ALL.len()).min(DoorKind::ALL.len() - 1);
                    let door = DoorKind::ALL[index];
                    (
                        format!(
                            "{}  {} GOLD{}",
                            door.name().to_ascii_uppercase(),
                            door.cost(),
                            if self.world.door_available(door) {
                                ""
                            } else {
                                "  NOT OFFERED HERE"
                            }
                        ),
                        format!(
                            "{} HP   {} / {} workshop points",
                            door.hp(),
                            self.world.manufacturing,
                            door.manufacturing_points()
                        ),
                    )
                }
            }
            Mode::Dig => ("THE HAND OF EVIL".to_string(), self.dig_detail()),
            Mode::Sell => (
                "SELL A TILE".to_string(),
                "Half the build cost is returned.".to_string(),
            ),
        };
        canvas.text_auto(
                        font,
                        950, 598, &fit_width(font, &title, 314), 1, GOLD);
        canvas.text_auto(
                        font,
                        950, 614, &fit_width(font, &detail, 314), 1, PARCHMENT);
        canvas.text_auto(
                        font,
                        950,
            630,
            &fit_width(font, &format!(
                "ARMY {}  HEROES {}  HUNGRY {}  TIRED {}",
                army_line(&self.world),
                self.world.heroes.len(),
                self.world
                    .creatures
                    .iter()
                    .filter(|creature| creature.hunger >= freedkii_core::HUNGER_LIMIT)
                    .count(),
                self.world
                    .creatures
                    .iter()
                    .filter(|creature| creature.fatigue >= freedkii_core::FATIGUE_LIMIT)
                    .count()
            ), 314),
            1,
            DIM,
        );
        canvas.text_auto(
                        font,
                        950,
            643,
            &fit_width(font, &format!(
                "WAGES {}  PAYDAY IN {}s  MORALE {}",
                self.world.wages_due(),
                self.world.payday_in() / freedkii_core::TICKS_PER_SECOND as u64,
                self.world
                    .creatures
                    .iter()
                    .map(|creature| creature.morale as u32)
                    .min()
                    .unwrap_or(100)
            ), 314),
            1,
            if self.world.wages_due() > self.world.gold {
                RED
            } else {
                DIM
            },
        );
        let objective = self.world.objective();
        canvas.text_auto(
                        font,
                        950, 656, &fit_width(font, &objective, 314), 1, GOLD);
    }

    fn draw_minimap(&self, canvas: &mut Canvas) {
        let font = self.art.as_ref().and_then(|art| art.font_small.as_ref());
        let (cx, cy) = minimap_centre();
        // A brass compass case around a dark glass well.
        canvas.circle(cx, cy, 60, [8, 6, 5, 255]);
        canvas.ring(cx, cy, 59, 2, [120, 94, 56, 255]);
        canvas.ring(cx, cy, 57, 1, GOLD_DARK);
        canvas.circle(cx, cy + 1, 54, [18, 14, 11, 255]);
        canvas.circle(cx, cy, 52, [26, 20, 16, 255]);
        for tick in 0..8 {
            let angle = tick as f64 * std::f64::consts::PI / 4.0;
            let (sin, cos) = angle.sin_cos();
            let long = tick % 2 == 0;
            let inner = if long { 48.0 } else { 50.0 };
            let x0 = cx + (cos * inner) as i32;
            let y0 = cy + (sin * inner) as i32;
            let x1 = cx + (cos * 53.0) as i32;
            let y1 = cy + (sin * 53.0) as i32;
            canvas.line(x0, y0, x1, y1, if long { GOLD } else { [96, 76, 50, 255] });
        }

        let map_w = 96.0;
        let map_h = 62.0;
        let origin_x = cx as f64 - map_w / 2.0;
        let origin_y = cy as f64 - map_h / 2.0;
        let (grid_w, grid_h) = (self.map_w(), self.map_h());
        // Size a tile swatch so neighbouring swatches meet; otherwise the
        // dark well shows through as stripes across the map.
        let swatch_w = (map_w / grid_w as f64).ceil() as i32;
        let swatch_h = (map_h / grid_h as f64).ceil() as i32;
        for y in 0..grid_h {
            for x in 0..grid_w {
                let tile = self.world.grid.get(x, y).unwrap_or(Tile::Rock);
                let px = origin_x + x as f64 / grid_w as f64 * map_w;
                let py = origin_y + y as f64 / grid_h as f64 * map_h;
                let dx = px - cx as f64;
                let dy = py - cy as f64;
                if dx * dx + dy * dy > 46.0 * 46.0 {
                    continue;
                }
                let colour = shade(base_colour(tile), 6);
                canvas.rect(px as i32, py as i32, swatch_w, swatch_h, colour);
            }
        }
        for creature in &self.world.creatures {
            let px = origin_x + creature.at.0 as f64 / grid_w as f64 * map_w;
            let py = origin_y + creature.at.1 as f64 / grid_h as f64 * map_h;
            canvas.rect(px as i32, py as i32, 2, 2, GREEN);
        }
        for hero in &self.world.heroes {
            let px = origin_x + hero.at.0 as f64 / grid_w as f64 * map_w;
            let py = origin_y + hero.at.1 as f64 / grid_h as f64 * map_h;
            canvas.rect(
                px as i32,
                py as i32,
                if hero.boss { 4 } else { 2 },
                if hero.boss { 4 } else { 2 },
                if hero.boss { GOLD } else { RED },
            );
        }
        let hx = origin_x + self.world.heart_at.0 as f64 / grid_w as f64 * map_w;
        let hy = origin_y + self.world.heart_at.1 as f64 / grid_h as f64 * map_h;
        canvas.rect(hx as i32 - 1, hy as i32 - 1, 4, 4, [248, 96, 82, 255]);

        // Where the window is looking, so panning has a frame of reference
        // on the compass.
        let view_x = origin_x + self.cam_x / grid_w as f64 * map_w;
        let view_y = origin_y + self.cam_y / grid_h as f64 * map_h;
        canvas.outline_diamond(view_x as i32, view_y as i32, 5, 3, [236, 214, 158, 255]);
        canvas.put(view_x as i32, view_y as i32, [250, 238, 200, 255]);

        canvas.text_auto_centred(font, cx, cy - 53, "N", 1, GOLD);
        canvas.text_auto_centred(font, cx, cy + 42, "S", 1, [110, 88, 58, 255]);
        canvas.text_auto_centred(font, cx - 46, cy - 6, "W", 1, [110, 88, 58, 255]);
        canvas.text_auto_centred(font, cx + 46, cy - 6, "E", 1, [110, 88, 58, 255]);
    }

    /// The opening briefing: the shipped `<LEVEL>_BRIEFING.str` table over a
    /// dark panel, beside the frontend's own picture of the realm, held until
    /// the player clicks or presses a key.
    fn draw_briefing(&self, canvas: &mut Canvas) {
        canvas.rect(0, VIEW_Y, VIEW_W, VIEW_H, [9, 7, 6, 255]);
        // The front end's own stone hall sits behind the parchment panel.
        if let Some(floor) = self.art.as_ref().and_then(|art| art.menu_floor.as_ref()) {
            canvas.art(floor, 0, VIEW_Y, VIEW_W, VIEW_H);
            canvas.blend_rect(0, VIEW_Y, VIEW_W, VIEW_H, [0, 0, 0, 110]);
        }
        canvas.rect(260, 80, 760, 448, PANEL);
        canvas.frame_rect(260, 80, 760, 448, 2, GOLD_DARK);
        canvas.frame_rect(266, 86, 748, 436, 1, PANEL_LIGHT);
        // The shipped table starts with the level's title and realm, then
        // its objectives; a level without one falls back to the canned name.
        let title = self
            .briefing
            .first()
            .map(|title| title.to_ascii_uppercase())
            .unwrap_or_else(|| "LEVEL BRIEFING".to_string());
        canvas.text_centred(VIEW_CX, 98, &title, 2, GOLD);
        let realm = self
            .briefing
            .get(1)
            .map(|realm| realm.to_ascii_uppercase())
            .unwrap_or_else(|| self.world.level_name().to_ascii_uppercase());
        canvas.text_centred(
            VIEW_CX,
            132,
            &format!("LEVEL {} - {}", self.world.level + 1, realm),
            1,
            PARCHMENT,
        );
        canvas.hline(300, 980, 148, GOLD_DARK);

        // The frontend names its pictures after the map file (`Level12-0.png`
        // for `level12Map.kld`), so the map's own stem selects one.
        let vignette = self
            .original_map
            .as_ref()
            .and_then(|path| path.file_stem())
            .and_then(|stem| stem.to_str())
            .and_then(|stem| {
                // Map files are `level12Map.kld`, while the pictures are
                // `Level12-0.png`, so the code is the stem without either.
                let lower = stem.to_ascii_lowercase();
                let key = lower.strip_prefix("level")?;
                let key = key.strip_suffix("map").unwrap_or(key);
                self.art.as_ref()?.vignette(key)
            });

        let mut y = 170;
        let mut lines = 0;
        if let Some(art) = vignette {
            canvas.art(art, 292, 166, 216, 168);
            canvas.frame_rect(292, 166, 216, 168, 1, GOLD_DARK);
            for line in self.briefing.iter().skip(2) {
                for wrapped in wrap(line, 52) {
                    if lines == 19 {
                        break;
                    }
                    canvas.text(530, y, &fit(&wrapped, 52), 1, PARCHMENT);
                    y += 12;
                    lines += 1;
                }
            }
            if lines == 0 {
                canvas.text(
                    530,
                    y,
                    "No briefing text was found in the install.",
                    1,
                    DIM,
                );
            }
        } else {
            for line in self.briefing.iter().skip(2) {
                for wrapped in wrap(line, 78) {
                    if lines == 19 {
                        break;
                    }
                    canvas.text_centred(VIEW_CX, y, &fit(&wrapped, 78), 1, PARCHMENT);
                    y += 12;
                    lines += 1;
                }
            }
            if lines == 0 {
                canvas.text_centred(
                    VIEW_CX,
                    y,
                    &fit("No briefing text was found in the install.", 78),
                    1,
                    DIM,
                );
            }
        }

        if let Some(logo) = self.art.as_ref().and_then(|art| art.logo.as_ref()) {
            canvas.art(logo, VIEW_W - 250, VIEW_Y + VIEW_H - 92, 220, 74);
        }
        canvas.text_centred(VIEW_CX, 500, "CLICK OR PRESS A KEY TO BEGIN", 1, GOLD);
    }

    fn draw_overlay(&self, canvas: &mut Canvas, outcome: Outcome) {
        canvas.rect(0, VIEW_Y, VIEW_W, VIEW_H, [9, 7, 6, 255]);
        canvas.rect(340, 128, 600, 340, PANEL);
        canvas.frame_rect(340, 128, 600, 340, 2, GOLD_DARK);
        canvas.frame_rect(346, 134, 588, 328, 1, PANEL_LIGHT);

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
        canvas.text_centred(VIEW_CX, 160, title, 3, colour);
        canvas.text_centred(
            VIEW_CX,
            208,
            &format!(
                "LEVEL {} - {}",
                self.world.level + 1,
                self.world.level_name().to_ascii_uppercase()
            ),
            1,
            PARCHMENT,
        );
        canvas.text_centred(VIEW_CX, 232, &fit(&self.world.score_summary(), 64), 1, DIM);
        let message = match outcome {
            Outcome::Victory if self.world.campaign_complete => {
                "All twenty Portal Gems are yours. The overworld is open."
            }
            Outcome::Victory => "Horny claims the Portal Gem. Descend to the next realm.",
            // A script's Lose Game or an expired time limit can end a map
            // with the heart still standing.
            Outcome::Defeat if self.world.heart_hp > 0 => "The realm is lost.",
            Outcome::Defeat => "Your dungeon heart is destroyed.",
        };
        canvas.text_centred(VIEW_CX, 262, message, 1, PARCHMENT);

        if outcome == Outcome::Victory
            && !self.world.campaign_complete
            && !self.world.is_skirmish()
        {
            let rect = next_button();
            canvas.rect(rect.x, rect.y, rect.w, rect.h, [92, 68, 34, 255]);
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
        canvas.frame_rect(rect.x, rect.y, rect.w, rect.h, 2, PANEL_LIGHT);
        canvas.text_centred(rect.x + rect.w / 2, rect.y + 16, "RESTART  R", 1, PARCHMENT);
    }
}

// ---------------------------------------------------------------------------
// Icons
// ---------------------------------------------------------------------------

fn draw_resource_icon(canvas: &mut Canvas, cx: i32, cy: i32, kind: u8) {
    match kind {
        0 => {
            canvas.circle(cx, cy + 1, 8, [92, 66, 24, 255]);
            canvas.circle(cx, cy + 1, 7, [208, 162, 54, 255]);
            canvas.circle(cx - 2, cy - 1, 4, [246, 214, 118, 255]);
        }
        1 => {
            canvas.diamond(cx, cy + 1, 8, 10, [26, 54, 96, 255]);
            canvas.diamond(cx, cy + 1, 6, 8, [66, 136, 206, 255]);
            canvas.diamond(cx - 1, cy - 1, 2, 3, [188, 232, 255, 255]);
        }
        2 => {
            canvas.rect(cx - 7, cy - 7, 14, 16, [58, 40, 76, 255]);
            canvas.rect(cx - 7, cy - 7, 3, 16, [38, 24, 52, 255]);
            canvas.frame_rect(cx - 7, cy - 7, 14, 16, 1, [156, 118, 190, 255]);
            canvas.hline(cx - 2, cx + 4, cy - 2, [196, 174, 222, 255]);
            canvas.hline(cx - 2, cx + 4, cy + 2, [196, 174, 222, 255]);
            canvas.hline(cx - 2, cx + 4, cy + 6, [196, 174, 222, 255]);
        }
        _ => {
            canvas.diamond(cx, cy + 1, 8, 10, [96, 26, 22, 255]);
            canvas.diamond(cx, cy + 1, 6, 8, [178, 46, 38, 255]);
            canvas.outline_diamond(cx, cy + 1, 8, 10, GOLD_DARK);
            canvas.circle(cx, cy, 2, [248, 208, 112, 255]);
        }
    }
}

fn draw_mode_icon(canvas: &mut Canvas, mode: Mode, cx: i32, cy: i32, colour: [u8; 4]) {
    match mode {
        Mode::Dig => {
            canvas.line(cx - 7, cy + 7, cx + 6, cy - 6, colour);
            canvas.line(cx + 1, cy - 8, cx + 8, cy - 1, colour);
            canvas.line(cx - 7, cy + 7, cx - 4, cy + 5, colour);
        }
        Mode::Rooms => {
            canvas.line(cx - 6, cy + 7, cx + 4, cy - 4, colour);
            canvas.rect(cx + 1, cy - 8, 8, 5, colour);
        }
        Mode::Creatures => {
            canvas.circle(cx, cy - 4, 4, colour);
            canvas.diamond(cx, cy + 4, 6, 5, colour);
        }
        Mode::Spells => {
            canvas.outline_diamond(cx, cy, 8, 5, colour);
            canvas.circle(cx, cy, 2, colour);
        }
        Mode::Workshop => {
            canvas.line(cx - 6, cy + 6, cx + 5, cy - 5, colour);
            canvas.circle(cx + 6, cy - 6, 3, colour);
            canvas.rect(cx - 8, cy + 5, 5, 3, colour);
        }
        Mode::Sell => {
            canvas.ring(cx, cy, 7, 2, colour);
            canvas.line(cx - 2, cy - 2, cx + 2, cy + 2, colour);
        }
    }
}

fn draw_room_icon(canvas: &mut Canvas, room: RoomKind, cx: i32, cy: i32) {
    let colour = shade(room_colour(room), 30);
    canvas.diamond(cx, cy + 4, 10, 5, colour);
    draw_room_prop(canvas, room, cx, cy + 1, 15);
}

/// Draw one posed retail mesh at a tile centre, flat-shaded.
///
/// The `.kmf` model space has z up, so the isometric projection uses the x/y
/// plane for the floor and z for height, with the model scaled to `height_px`.
/// Triangles are painter-sorted by depth; the original's winding is not
/// established, so faces are lit two-sided.
fn draw_mesh(
    canvas: &mut Canvas,
    mesh: &MeshArt,
    cx: i32,
    cy: i32,
    colour: [u8; 4],
    height_px: f64,
    frame: f32,
) {
    let span = (mesh.max[2] - mesh.min[2]).max(1e-3);
    let scale = height_px / span;
    let mid_x = (mesh.min[0] + mesh.max[0]) / 2.0;
    let mid_y = (mesh.min[1] + mesh.max[1]) / 2.0;
    // The model's z axis points down, so its feet are at the larger bound.
    let base_z = mesh.max[2];
    const LIGHT: [f64; 3] = [-0.30, -0.42, 0.86];

    let mut faces: Vec<(f64, [(i32, i32); 3], f64)> = Vec::new();
    for (group, triangles) in mesh.anim.groups.iter().zip(&mesh.triangles) {
        let positions: Vec<[f32; 3]> = group
            .vertices
            .iter()
            .map(|vertex| {
                mesh.anim
                    .vertex_position_at(vertex.itab_index, frame)
                    .unwrap_or([0.0; 3])
            })
            .collect();
        for triangle in triangles {
            let [a, b, c] = triangle.map(|index| positions[index as usize]);
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let normal = [
                e1[1] as f64 * e2[2] as f64 - e1[2] as f64 * e2[1] as f64,
                e1[2] as f64 * e2[0] as f64 - e1[0] as f64 * e2[2] as f64,
                e1[0] as f64 * e2[1] as f64 - e1[1] as f64 * e2[0] as f64,
            ];
            let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2])
                .sqrt()
                .max(1e-9);
            let light = ((normal[0] * LIGHT[0] + normal[1] * LIGHT[1] + normal[2] * LIGHT[2])
                / length)
                .abs();
            let point = |p: [f32; 3]| -> (i32, i32, f64) {
                let x = p[0] as f64 - mid_x;
                let y = p[1] as f64 - mid_y;
                let z = p[2] as f64 - base_z;
                (
                    (cx as f64 + (x - y) * scale * 0.60).round() as i32,
                    (cy as f64 + (x + y) * scale * 0.30 + z * scale).round() as i32,
                    x + y,
                )
            };
            let (ax, ay, ad) = point(a);
            let (bx, by, bd) = point(b);
            let (qx, qy, qd) = point(c);
            faces.push(((ad + bd + qd) / 3.0, [(ax, ay), (bx, by), (qx, qy)], light));
        }
    }
    faces.sort_by(|left, right| {
        left.0
            .partial_cmp(&right.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for (_, points, light) in faces {
        canvas.triangle(points, shade(colour, (light * 60.0) as i32 - 45));
    }
}

fn draw_creature_icon(canvas: &mut Canvas, kind: CreatureKind, cx: i32, cy: i32) {
    let colour = creature_colour(kind);
    canvas.circle(cx, cy - 5, 4, colour);
    canvas.diamond(cx, cy + 3, 6, 5, colour);
    canvas.put(cx - 2, cy - 6, [24, 18, 18, 255]);
    canvas.put(cx + 2, cy - 6, [24, 18, 18, 255]);
}

fn draw_trap_icon(canvas: &mut Canvas, trap: TrapKind, cx: i32, cy: i32) {
    let colour = [206, 176, 96, 255];
    match trap {
        TrapKind::Spike => {
            for dx in [-7, -3, 1, 5] {
                canvas.line(cx + dx, cy + 7, cx + dx + 2, cy - 7, colour);
            }
        }
        TrapKind::Lightning => {
            canvas.line(cx + 4, cy - 8, cx - 3, cy, colour);
            canvas.line(cx - 3, cy, cx + 4, cy, colour);
            canvas.line(cx + 4, cy, cx - 2, cy + 8, colour);
        }
        TrapKind::Gas => {
            canvas.circle(cx - 3, cy - 2, 5, [132, 156, 96, 255]);
            canvas.circle(cx + 4, cy + 2, 4, [154, 180, 110, 255]);
        }
        TrapKind::Fireburst => {
            canvas.diamond(cx, cy, 5, 7, [210, 92, 46, 255]);
            canvas.diamond(cx, cy + 2, 3, 4, [242, 190, 80, 255]);
        }
        TrapKind::Boulder => canvas.circle(cx, cy, 8, [128, 116, 104, 255]),
        TrapKind::Alarm => {
            canvas.circle(cx, cy - 1, 6, [174, 158, 96, 255]);
            canvas.line(cx - 4, cy + 7, cx + 4, cy + 7, colour);
        }
        TrapKind::Sentry => {
            canvas.rect(cx - 6, cy + 3, 12, 4, [150, 154, 162, 255]);
            canvas.circle(cx, cy - 2, 6, [150, 154, 162, 255]);
            canvas.line(cx, cy - 2, cx + 7, cy - 7, colour);
        }
        TrapKind::Freeze => {
            canvas.line(cx, cy - 8, cx, cy + 8, [186, 226, 246, 255]);
            canvas.line(cx - 7, cy - 4, cx + 7, cy + 4, [186, 226, 246, 255]);
            canvas.line(cx - 7, cy + 4, cx + 7, cy - 4, [186, 226, 246, 255]);
        }
        TrapKind::Fear => {
            canvas.circle(cx, cy, 7, [126, 96, 148, 255]);
            canvas.put(cx - 3, cy - 2, [24, 18, 32, 255]);
            canvas.put(cx + 3, cy - 2, [24, 18, 32, 255]);
            canvas.line(cx - 3, cy + 4, cx + 3, cy + 4, [24, 18, 32, 255]);
        }
        TrapKind::Trigger => {
            canvas.rect(cx - 6, cy - 6, 12, 12, [172, 146, 96, 255]);
            canvas.put(cx, cy, [64, 48, 32, 255]);
            canvas.frame_rect(cx - 6, cy - 6, 12, 12, 2, [222, 194, 132, 255]);
        }
        TrapKind::GuardPost => {
            canvas.rect(cx - 6, cy - 4, 12, 12, [156, 144, 120, 255]);
            canvas.line(cx, cy - 9, cx, cy - 4, colour);
            canvas.line(cx, cy - 9, cx + 5, cy - 6, colour);
            canvas.line(cx + 5, cy - 6, cx, cy - 4, colour);
        }
    }
}

fn draw_door_icon(canvas: &mut Canvas, door: DoorKind, cx: i32, cy: i32) {
    let colour = match door {
        DoorKind::Wooden => [132, 92, 54, 255],
        DoorKind::Steel => [152, 158, 168, 255],
        DoorKind::Braced => [104, 76, 48, 255],
        DoorKind::Magic => [112, 90, 172, 255],
        DoorKind::Secret => [96, 92, 84, 255],
        DoorKind::Barricade | DoorKind::HeroBarricade => [150, 118, 70, 255],
        DoorKind::HeroPortcullis => [140, 146, 156, 255],
    };
    canvas.rect(cx - 8, cy - 8, 16, 17, colour);
    canvas.frame_rect(cx - 8, cy - 8, 16, 17, 2, shade(colour, 36));
    canvas.circle(cx, cy, 1, GOLD);
}

fn draw_spell_icon(canvas: &mut Canvas, spell: Spell, cx: i32, cy: i32) {
    let colour = [206, 176, 236, 255];
    match spell {
        Spell::SightOfEvil => {
            canvas.outline_diamond(cx, cy, 9, 5, colour);
            canvas.circle(cx, cy, 2, colour);
        }
        Spell::CallToArms => {
            canvas.line(cx, cy + 7, cx, cy - 8, colour);
            canvas.rect(cx, cy - 8, 8, 5, colour);
        }
        Spell::Thunderbolt => {
            canvas.line(cx + 2, cy - 8, cx - 3, cy, colour);
            canvas.line(cx - 3, cy, cx + 2, cy, colour);
            canvas.line(cx + 2, cy, cx - 2, cy + 8, colour);
        }
        Spell::Heal => {
            canvas.diamond(cx, cy, 5, 6, [230, 96, 110, 255]);
            canvas.rect(cx - 1, cy - 3, 2, 6, PARCHMENT);
            canvas.rect(cx - 3, cy - 1, 6, 2, PARCHMENT);
        }
        Spell::Chicken => {
            canvas.circle(cx - 1, cy - 2, 4, PARCHMENT);
            canvas.line(cx + 3, cy - 3, cx + 7, cy - 3, GOLD);
            canvas.put(cx + 6, cy - 4, GOLD);
        }
        Spell::OneShotReaper => {
            canvas.circle(cx, cy - 1, 5, PARCHMENT);
            canvas.put(cx - 2, cy - 2, [24, 18, 18, 255]);
            canvas.put(cx + 2, cy - 2, [24, 18, 18, 255]);
            canvas.line(cx - 4, cy + 5, cx + 4, cy + 5, PARCHMENT);
        }
        Spell::Tremor => {
            for i in 0..3 {
                canvas.line(cx - 8, cy + i * 4 - 3, cx + 8, cy + i * 4 - 3, colour);
            }
        }
        Spell::CreateGold => {
            canvas.ring(cx, cy, 6, 2, GOLD);
            canvas.line(cx - 1, cy - 2, cx + 1, cy + 2, GOLD);
        }
        Spell::Inferno => {
            canvas.diamond(cx, cy + 1, 5, 6, [244, 128, 48, 255]);
            canvas.diamond(cx, cy + 3, 3, 4, [250, 210, 90, 255]);
        }
        Spell::Turncoat => {
            canvas.line(cx - 7, cy, cx + 5, cy, colour);
            canvas.line(cx + 2, cy - 3, cx + 6, cy, colour);
            canvas.line(cx + 2, cy + 3, cx + 6, cy, colour);
        }
        Spell::SummonHorny => {
            canvas.line(cx - 5, cy + 6, cx - 8, cy - 6, [230, 210, 180, 255]);
            canvas.line(cx + 5, cy + 6, cx + 8, cy - 6, [230, 210, 180, 255]);
            canvas.diamond(cx, cy + 2, 4, 5, RED);
        }
        Spell::Possession => {
            // An eye over a creature: the Keeper looking through its servant.
            canvas.outline_diamond(cx, cy, 8, 5, colour);
            canvas.circle(cx, cy, 3, colour);
            canvas.put(cx, cy, [24, 18, 18, 255]);
        }
        Spell::CreateImp => {
            // A small horned worker silhouette.
            canvas.circle(cx, cy - 3, 4, PARCHMENT);
            canvas.line(cx - 5, cy + 6, cx, cy + 1, PARCHMENT);
            canvas.line(cx + 5, cy + 6, cx, cy + 1, PARCHMENT);
            canvas.put(cx - 2, cy - 4, [24, 18, 18, 255]);
            canvas.put(cx + 2, cy - 4, [24, 18, 18, 255]);
        }
    }
}

// ---------------------------------------------------------------------------
// Art
// ---------------------------------------------------------------------------

fn draw_torch(canvas: &mut Canvas, cx: i32, cy: i32, half_w: i32) {
    canvas.rect(cx - 1, cy - 4, 3, 9, [90, 66, 42, 255]);
    canvas.diamond(cx, cy - 7, 2, 4, [246, 166, 62, 255]);
    canvas.diamond(cx, cy - 8, 1, 2, [250, 232, 140, 255]);
    if half_w > 20 {
        canvas.put(cx, cy - 1, [220, 120, 60, 255]);
    }
}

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

/// Draw one recovered auto-placed room object at its tile position, including
/// the 12-bit tile offset the engine stores for block-two edge objects.
fn draw_room_object_prop(
    canvas: &mut Canvas,
    object: RoomObject,
    cx: i32,
    cy: i32,
    half_w: i32,
) {
    let s = (half_w as f64 / 15.0).max(1.0);
    let d = |value: i32| (value as f64 * s) as i32;
    let stone = [142, 142, 152, 255];
    let dark = [84, 84, 94, 255];
    match object.kind {
        75 => {
            canvas.ellipse(cx, cy + d(3), d(6), d(2), [36, 36, 40, 255]);
            canvas.rect(cx - d(4), cy - d(4), d(9), d(8), stone);
            canvas.rect(cx - d(5), cy - d(5), d(11), d(2), shade(stone, 34));
            canvas.rect(cx - 1, cy - d(3), 2, d(5), dark);
            canvas.rect(cx - d(2), cy - d(2), d(5), 2, dark);
        }
        31..=34 => {
            let tone = shade(stone, -10 + (object.kind as i32 - 31) * 8);
            let width = if object.kind % 2 == 0 { d(6) } else { d(5) };
            canvas.ellipse(cx, cy + d(3), d(4), d(2), [36, 36, 40, 255]);
            canvas.rect(cx - width / 2, cy - d(4), width, d(7), tone);
            canvas.rect(cx - width / 2 + 1, cy - d(5), width - 2, d(2), shade(tone, 26));
            canvas.rect(cx - 1, cy - d(2), 2, d(3), dark);
        }
        35 => {
            canvas.ellipse(cx, cy + d(1), d(5), d(2), [156, 126, 70, 255]);
            for (dx, dy) in [(-2, 0), (1, 0), (0, -1)] {
                canvas.circle(cx + d(dx), cy + d(dy), d(1), [238, 232, 206, 255]);
            }
        }
        66 => {
            canvas.ellipse(cx, cy + d(3), d(5), d(2), [36, 36, 40, 255]);
            canvas.rect(cx - d(5), cy - d(2), d(11), d(5), [190, 186, 174, 255]);
            canvas.rect(cx - d(4), cy - d(4), d(9), d(2), [226, 220, 204, 255]);
            canvas.diamond(cx, cy - d(5), d(2), d(1), [230, 180, 90, 255]);
        }
        70 => {
            canvas.ellipse(cx, cy + d(3), d(4), d(2), [36, 36, 40, 255]);
            canvas.rect(cx - 1, cy - d(3), 2, d(7), [126, 112, 92, 255]);
            canvas.rect(cx - d(4), cy - d(1), d(9), 2, [170, 170, 180, 255]);
            canvas.diamond(cx, cy - d(5), d(2), d(2), [208, 208, 220, 255]);
        }
        80 => {
            canvas.ellipse(cx, cy + d(3), d(5), d(2), [36, 36, 40, 255]);
            canvas.rect(cx - d(4), cy - d(3), d(9), d(3), [96, 92, 96, 255]);
            canvas.rect(cx - d(2), cy, d(5), d(4), [120, 116, 120, 255]);
            canvas.rect(cx - d(3), cy - d(4), d(3), d(4), [142, 138, 142, 255]);
        }
        95 => {
            canvas.ellipse(cx, cy + d(3), d(4), d(2), [36, 36, 40, 255]);
            canvas.rect(cx - 1, cy - d(2), 2, d(6), [140, 104, 60, 255]);
            canvas.circle(cx, cy - d(4), d(3), [196, 170, 96, 255]);
            canvas.ring(cx, cy - d(4), d(3), 1, [88, 64, 32, 255]);
            canvas.put(cx, cy - d(4), [250, 236, 172, 255]);
        }
        109 | 116 => {
            canvas.ellipse(cx, cy + d(3), d(4), d(2), [36, 36, 40, 255]);
            if object.kind == 109 {
                canvas.rect(cx - d(4), cy - d(4), d(9), d(8), [126, 92, 58, 255]);
                canvas.rect(cx - d(4), cy - d(2), d(9), 1, [84, 58, 34, 255]);
                canvas.put(cx, cy, [214, 186, 112, 255]);
            } else {
                for i in 0..3 {
                    canvas.rect(
                        cx - d(4) + i * d(3),
                        cy - d(4),
                        1,
                        d(8),
                        [160, 160, 168, 255],
                    );
                }
                canvas.rect(cx - d(5), cy - d(4), d(10), 1, [160, 160, 168, 255]);
            }
        }
        111 => {
            canvas.ellipse(cx, cy + d(3), d(3), d(1), [36, 36, 40, 255]);
            canvas.rect(cx - d(2), cy + d(1), d(5), d(2), [150, 120, 60, 255]);
            canvas.rect(cx - 1, cy - d(5), 2, d(6), [206, 176, 92, 255]);
            canvas.put(cx, cy - d(6), [255, 220, 120, 255]);
            canvas.put(cx, cy - d(7), [255, 160, 60, 255]);
        }
        8 => {
            canvas.ring(cx, cy, d(4), 1, [150, 110, 150, 255]);
            canvas.line(cx - d(4), cy, cx + d(4), cy, [150, 110, 150, 255]);
            canvas.line(cx, cy - d(4), cx, cy + d(4), [150, 110, 150, 255]);
            canvas.put(cx, cy, [214, 180, 214, 255]);
        }
        _ => {
            let tint = (object.kind as i32 * 13) % 31 - 15;
            let colour = shade(room_colour(object.room), 52 + tint);
            canvas.ellipse(cx, cy + d(2), d(4), d(2), [30, 26, 24, 255]);
            canvas.rect(cx - d(3), cy - d(2), d(6), d(4), colour);
            canvas.rect(cx - d(3), cy - d(2), d(6), 1, shade(colour, 32));
            canvas.rect(cx - d(3), cy + d(1), d(6), 1, shade(colour, -28));
        }
    }
}

fn draw_room_prop(canvas: &mut Canvas, room: RoomKind, cx: i32, top: i32, half_w: i32) {
    let s = (half_w as f64 / 15.0).max(1.0);
    let d = |value: i32| (value as f64 * s) as i32;
    match room {
        RoomKind::Treasury => {
            for (dx, dy) in [(-4, 0), (1, -2), (4, 1)] {
                canvas.rect(cx + d(dx), top + d(dy), d(3), d(2), [236, 200, 82, 255]);
            }
        }
        RoomKind::Lair => {
            canvas.rect(cx - d(7), top - d(2), d(14), d(5), [78, 50, 40, 255]);
            canvas.rect(cx - d(6), top - d(1), d(3), d(3), [164, 148, 132, 255]);
        }
        RoomKind::TrainingRoom => {
            canvas.line(cx, top + d(4), cx, top - d(6), [162, 128, 86, 255]);
            canvas.line(
                cx - d(5),
                top - d(3),
                cx + d(5),
                top - d(3),
                [162, 128, 86, 255],
            );
        }
        RoomKind::Hatchery => {
            for (dx, dy) in [(-4, 1), (2, 2), (5, -1)] {
                canvas.circle(cx + d(dx), top + d(dy), d(2), [228, 218, 192, 255]);
            }
        }
        RoomKind::Library => {
            canvas.rect(cx - d(6), top - d(4), d(12), d(8), [58, 42, 34, 255]);
            for row in 0..3 {
                canvas.rect(
                    cx - d(5),
                    top - d(3) + row * d(3),
                    d(10),
                    d(1),
                    [120, 150, 190, 255],
                );
            }
        }
        RoomKind::GuardRoom => {
            canvas.line(
                cx - d(5),
                top + d(3),
                cx - d(5),
                top - d(4),
                [170, 150, 120, 255],
            );
            canvas.line(
                cx - d(7),
                top - d(2),
                cx - d(3),
                top - d(4),
                [200, 200, 210, 255],
            );
            canvas.line(
                cx + d(5),
                top + d(3),
                cx + d(5),
                top - d(4),
                [170, 150, 120, 255],
            );
            canvas.line(
                cx + d(3),
                top - d(2),
                cx + d(7),
                top - d(4),
                [200, 200, 210, 255],
            );
        }
        RoomKind::Workshop => {
            canvas.rect(cx - d(6), top - d(1), d(12), d(4), [86, 82, 84, 255]);
            canvas.rect(cx - d(3), top - d(5), d(6), d(4), [110, 106, 108, 255]);
        }
        RoomKind::Casino => {
            canvas.diamond(cx, top, d(6), d(4), [60, 128, 78, 255]);
            canvas.rect(cx - 1, top - 1, 2, 2, [240, 238, 220, 255]);
        }
        RoomKind::Temple => {
            canvas.rect(cx - d(5), top - d(2), d(10), d(6), [206, 200, 184, 255]);
            canvas.rect(cx - 1, top - d(8), 2, d(6), [240, 226, 160, 255]);
            canvas.put(cx, top - d(9), [250, 210, 90, 255]);
        }
        RoomKind::Prison => {
            for i in 0..4 {
                canvas.rect(
                    cx - d(6) + i * d(4),
                    top - d(6),
                    1,
                    d(11),
                    [140, 140, 148, 255],
                );
            }
            canvas.rect(cx - d(7), top - d(6), d(14), 1, [140, 140, 148, 255]);
        }
        RoomKind::CombatPit => {
            canvas.outline_diamond(cx, top, d(7), d(4), [198, 92, 80, 255]);
            canvas.put(cx, top, [230, 180, 120, 255]);
        }
        RoomKind::Graveyard => {
            canvas.rect(cx - d(3), top - d(5), d(7), d(9), [142, 142, 150, 255]);
            canvas.rect(cx - d(2), top - d(4), d(5), d(2), [104, 104, 112, 255]);
            canvas.line(cx, top + 1, cx, top + d(4), [104, 104, 112, 255]);
        }
        RoomKind::TortureChamber => {
            canvas.line(
                cx - d(5),
                top - d(4),
                cx + d(5),
                top + d(4),
                [150, 110, 150, 255],
            );
            canvas.line(
                cx + d(5),
                top - d(4),
                cx - d(5),
                top + d(4),
                [150, 110, 150, 255],
            );
        }
        RoomKind::WoodenBridge => {
            for i in -5..=5 {
                canvas.line(
                    cx + d(i),
                    top - d(3),
                    cx + d(i),
                    top + d(3),
                    [148, 108, 64, 255],
                );
            }
            canvas.line(cx - d(6), top, cx + d(6), top, [96, 68, 40, 255]);
        }
        RoomKind::StoneBridge => {
            for (dx, dy) in [(-5, 2), (0, 2), (5, 2), (-3, -2), (2, -2)] {
                canvas.rect(
                    cx + d(dx),
                    top + d(dy),
                    d(4),
                    d(3),
                    [142, 142, 148, 255],
                );
            }
        }
        RoomKind::DungeonHeart => {}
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
    half_w: i32,
) {
    let feet = cy + 5 * half_w / 15;
    canvas.ellipse(cx, feet + 1, radius + 1, 3, [10, 8, 8, 255]);
    canvas.rect(cx - radius / 2, feet - 5, 3, 5, shade(colour, -52));
    canvas.rect(cx + radius / 2 - 3, feet - 5, 3, 5, shade(colour, -46));
    canvas.diamond(cx, feet - 10, radius, radius + 2, shade(colour, -20));
    canvas.diamond(cx, feet - 10, radius - 1, radius + 1, colour);
    canvas.diamond(cx, feet - 11, radius - 3, radius - 1, shade(colour, 20));
    canvas.circle(
        cx,
        feet - 10 - radius - 1,
        (radius / 2).max(3),
        shade(colour, 30),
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
        let bar_y = feet - 19 - radius;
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

/// The track that should be playing, if any.
///
/// A film carries its own soundtrack, so the dungeon or front-end loop stays
/// silent while one is on screen; both come back when it ends or is skipped.
fn wanted_track(sound: bool, menu: bool, film: bool) -> Option<Track> {
    if !sound || film {
        None
    } else if menu {
        Some(Track::Menu)
    } else {
        Some(Track::Dungeon)
    }
}

fn draw_heart(canvas: &mut Canvas, cx: i32, cy: i32, tick: u64, half_w: i32) {
    let s = (half_w as f64 / 15.0).max(1.0);
    let d = |value: i32| (value as f64 * s) as i32;
    let pulse = (tick / 6 % 4) as i32;
    let base = cy - d(4);
    canvas.ellipse(cx, base + d(8), d(22) + pulse, d(6), [28, 8, 12, 255]);
    canvas.diamond(cx, base - d(12), d(15) + pulse, d(17), [96, 12, 18, 255]);
    canvas.diamond(cx, base - d(14), d(12) + pulse, d(14), [198, 34, 40, 255]);
    canvas.diamond(
        cx,
        base - d(16),
        d(8) + pulse / 2,
        d(10),
        [246, 92, 88, 255],
    );
    canvas.outline_diamond(cx, base - d(14), d(13) + pulse, d(15), [255, 206, 190, 255]);
    canvas.rect(cx - 2, base - d(26), 4, d(14), [255, 136, 132, 255]);
    canvas.rect(cx - d(7), base - d(21), d(14), 4, [255, 136, 132, 255]);
}

fn trap_colour(kind: TrapKind) -> [u8; 4] {
    match kind {
        TrapKind::Spike => [220, 220, 230, 255],
        TrapKind::Lightning => [148, 206, 255, 255],
        TrapKind::Gas => [136, 212, 114, 255],
        TrapKind::Fireburst => [250, 140, 60, 255],
        TrapKind::Boulder => [164, 146, 120, 255],
        TrapKind::Alarm => [240, 200, 90, 255],
        TrapKind::Sentry => [196, 202, 212, 255],
        TrapKind::Freeze => [186, 226, 246, 255],
        TrapKind::Fear => [160, 126, 188, 255],
        TrapKind::Trigger => [212, 184, 120, 255],
        TrapKind::GuardPost => [186, 170, 138, 255],
    }
}

fn draw_trap(canvas: &mut Canvas, trap: &Trap, cx: i32, cy: i32, half_w: i32) {
    let s = (half_w as f64 / 15.0).max(1.0);
    let colour = trap_colour(trap.kind);
    for i in -1..=1 {
        let x = cx + (i as f64 * 6.0 * s) as i32;
        canvas.line(x, cy + 2, x, cy - (6.0 * s) as i32, colour);
        canvas.put(x, cy - (7.0 * s) as i32, colour);
    }
}

fn door_colour(kind: DoorKind) -> [u8; 4] {
    match kind {
        DoorKind::Wooden => [122, 84, 48, 255],
        DoorKind::Steel => [120, 128, 140, 255],
        DoorKind::Braced => [100, 74, 46, 255],
        DoorKind::Magic => [108, 84, 180, 255],
        DoorKind::Secret => [88, 84, 76, 255],
        DoorKind::Barricade | DoorKind::HeroBarricade => [138, 108, 64, 255],
        DoorKind::HeroPortcullis => [128, 134, 144, 255],
    }
}

fn draw_door_health(canvas: &mut Canvas, door: &Door, cx: i32, cy: i32) {
    let health = ((door.hp.max(0) as i64 * 24) / 120).clamp(0, 24) as i32;
    canvas.rect(cx - 12, cy + 6, 24, 2, [20, 14, 16, 255]);
    canvas.rect(cx - 12, cy + 6, health, 2, GREEN);
}

/// The health flower the script raises over the Keeper's creatures (action
/// 30).
///
/// The retail picture ships no flower sprite or model, so FreeDKII draws its
/// own: one petal per fifth of health and a twelve-dot clock around the
/// centre for progress toward the next experience level, matching the Prima
/// guide's description ("all creatures have a flower over their head, to
/// track their current Health and experience ... the clock display on the
/// flower tells you how close your creatures are to reaching their next
/// level"). A lost petal is dim, so a nearly dead creature shows two bright
/// petals as the guide's conversion advice expects.
fn draw_health_flower(
    canvas: &mut Canvas,
    creature: &Creature,
    cx: i32,
    cy: i32,
    half_w: i32,
) {
    let petal = (half_w / 12).max(2);
    let ring = petal * 2 + 1;
    let lit = ((creature.hp.max(0) as i64 * 5) / creature.max_hp().max(1) as i64).clamp(0, 5);
    for index in 0..5 {
        let angle =
            -std::f64::consts::FRAC_PI_2 + index as f64 * std::f64::consts::TAU / 5.0;
        let px = cx + (angle.cos() * ring as f64).round() as i32;
        let py = cy + (angle.sin() * ring as f64).round() as i32;
        let colour = if i64::from(index) < lit {
            [214, 46, 46, 255]
        } else {
            [86, 40, 40, 255]
        };
        canvas.circle(px, py, petal, colour);
    }
    // The experience clock: twelve dots around the centre, filled up to the
    // creature's progress between its current and next level thresholds.
    let level = creature.level();
    let start = creature.curves.total_xp_for(level);
    let next = creature.curves.total_xp_for(level + 1);
    let progress = if next > start {
        (creature.xp.saturating_sub(start) as f64 / (next - start) as f64).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let dots = (progress * 12.0).round() as usize;
    for dot in 0..12 {
        let angle =
            -std::f64::consts::FRAC_PI_2 + dot as f64 * std::f64::consts::TAU / 12.0;
        let px = cx + (angle.cos() * (petal + 1) as f64).round() as i32;
        let py = cy + (angle.sin() * (petal + 1) as f64).round() as i32;
        let colour = if dot < dots {
            [250, 226, 120, 255]
        } else {
            [84, 76, 48, 255]
        };
        canvas.put(px, py, colour);
    }
    canvas.circle(cx, cy, (petal - 1).max(1), [244, 238, 208, 255]);
}

/// The objective marker a script's Make Objective action raises over the
/// thing whose tree fired it (action 42).
///
/// The retail level files carry no marker sprite, so FreeDKII draws its own:
/// a gold arrow bobbing above the thing, the shape the HUD uses for a target.
/// The script's six slots name only the thing and keep the type byte at
/// `params[0]`, which no shipped table turns into a different picture.
fn draw_objective_marker(canvas: &mut Canvas, cx: i32, cy: i32, tick: u64) {
    let top = cy - ((tick / 4) % 6) as i32;
    for row in 0..7 {
        let half = 6 - row;
        canvas.rect(cx - half, top + row, half * 2 + 1, 1, [250, 206, 92, 255]);
    }
    canvas.rect(cx, top + 7, 1, 4, [168, 132, 52, 255]);
}

fn draw_door(canvas: &mut Canvas, door: &Door, cx: i32, cy: i32, half_w: i32) {
    let s = (half_w as f64 / 15.0).max(1.0);
    let base = door_colour(door.kind);
    canvas.rect(
        cx - (12.0 * s) as i32,
        cy - (16.0 * s) as i32,
        (24.0 * s) as i32,
        (20.0 * s) as i32,
        shade(base, -30),
    );
    for i in 0..4 {
        let x = cx - (11.0 * s) as i32 + (i as f64 * 6.0 * s) as i32;
        canvas.rect(
            x,
            cy - (15.0 * s) as i32,
            (4.0 * s) as i32,
            (18.0 * s) as i32,
            base,
        );
        canvas.rect(
            x,
            cy - (15.0 * s) as i32,
            1,
            (18.0 * s) as i32,
            shade(base, 22),
        );
    }
    canvas.rect(
        cx - (13.0 * s) as i32,
        cy - (18.0 * s) as i32,
        (26.0 * s) as i32,
        3,
        shade(base, 32),
    );
    draw_door_health(canvas, door, cx, cy);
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
    pan_last: Option<PhysicalPosition<f64>>,
    /// Whether Ctrl is held, for Ctrl+G and creeping.
    control: bool,
    /// Whether Shift is held, for running.
    shift: bool,
    shown_level: u32,
    /// The track playing, if any.
    music: Option<Music>,
    /// The track that could not be started, so a machine with no player is
    /// not asked for one sixty times a second.
    music_failed: Option<Track>,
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
            pan_last: None,
            control: false,
            shift: false,
            shown_level: options.level,
            music: None,
            music_failed: None,
            fatal: None,
        }
    }

    /// Keep one track playing: the front end's while a menu is up, a level's
    /// while the dungeon runs, and nothing when SOUND is off or a film owns
    /// the screen.
    fn sync_music(&mut self) {
        let wanted = wanted_track(
            self.game.sound,
            self.game.menu.is_some(),
            self.game.showing_movie(),
        );
        if self.music.as_ref().map(Music::track) == wanted {
            return;
        }
        self.music = None;
        let Some(track) = wanted else {
            self.music_failed = None;
            return;
        };
        if self.music_failed == Some(track) {
            return;
        }
        self.music = freedkii_audio::play_music(track);
        self.music_failed = if self.music.is_none() { Some(track) } else { None };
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

    fn screen_scale(&self) -> f64 {
        let width = self.size.width as f64;
        let height = self.size.height as f64;
        (width / LOGICAL_W as f64).min(height / LOGICAL_H as f64)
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
            Ok(window) => {
                // The game draws the shipped Hand of Evil itself.
                window.set_cursor_visible(false);
                Arc::new(window)
            }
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
            WindowEvent::ModifiersChanged(modifiers) => {
                self.control = modifiers.state().control_key();
                self.shift = modifiers.state().shift_key();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(position);
                if let Some(last) = self.pan_last {
                    let scale = self.screen_scale().max(0.001);
                    self.game
                        .pan_screen((position.x - last.x) / scale, (position.y - last.y) / scale);
                    self.pan_last = Some(position);
                } else if let Some((x, y)) = self.logical_cursor() {
                    self.game.hover_at(x, y);
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor = None;
                self.game.hover = None;
                self.game.pointer = None;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button == MouseButton::Middle {
                    self.pan_last = match state {
                        ElementState::Pressed => self.cursor,
                        ElementState::Released => None,
                    };
                    return;
                }
                if let Some((x, y)) = self.logical_cursor() {
                    match state {
                        ElementState::Pressed => {
                            let click = match button {
                                MouseButton::Right => Click::Right,
                                _ => Click::Left,
                            };
                            self.game.press_with(x, y, click);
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
                    self.game.zoom_by(if direction > 0.0 { 1 } else { -1 });
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return;
                }
                // The save/load window is modal over both the front end and
                // the dungeon: Escape closes it and every other key is
                // swallowed, so nothing moves under it.
                if self.game.slots_open() {
                    if matches!(&event.logical_key, Key::Named(NamedKey::Escape)) {
                        self.game.close_slots();
                    }
                    return;
                }
                // The front end owns the keyboard: any key leaves the title
                // picture, every other key is ignored there.
                if self.game.menu_active() {
                    match &event.logical_key {
                        Key::Character(text) => {
                            self.game.key(text);
                        }
                        _ => {
                            self.game.key("");
                        }
                    }
                    return;
                }
                match &event.logical_key {
                    Key::Named(NamedKey::Escape) => {
                        if self.game.showing_movie() {
                            self.game.skip_movie();
                        } else if !self.game.release_possession() {
                            event_loop.exit();
                        }
                    }
                    Key::Named(NamedKey::Space) => {
                        if !self.game.fire_possessed() {
                            self.game.toggle_pause();
                        }
                    }
                    Key::Named(NamedKey::Insert) => {
                        self.game.toggle_sniper_view();
                    }
                    Key::Named(NamedKey::Tab) => self.game.cycle_selection(1),
                    Key::Named(NamedKey::F5) => self.game.quicksave(),
                    Key::Named(NamedKey::F9) => self.game.quickload(),
                    Key::Named(NamedKey::Home) => self.game.centre_heart(),
                    Key::Named(NamedKey::ArrowLeft) => self.game.pan(-1.5, 0.0),
                    Key::Named(NamedKey::ArrowRight) => self.game.pan(1.5, 0.0),
                    Key::Named(NamedKey::ArrowUp) => self.game.pan(0.0, -1.5),
                    Key::Named(NamedKey::ArrowDown) => self.game.pan(0.0, 1.5),
                    Key::Character(text) => {
                        if self.control && text.eq_ignore_ascii_case("g") {
                            self.game.release_possessed_group();
                        } else {
                            self.game.key_with_modifiers(
                                text,
                                self.shift,
                                self.control,
                            );
                        }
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
        self.sync_music();
        if self.game.quit_requested() {
            event_loop.exit();
            return;
        }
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
    use freedkii_core::{
        ResearchStep, SacrificeItem, SacrificeRecipe, TempleReward, SACRIFICE_CREATURE,
        SACRIFICE_REWARD_CREATURE, SACRIFICE_REWARD_OBJECT,
    };

    fn options() -> GuiOptions {
        GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: None,
            movies: false,
            menu: false,
        }
    }

    fn game() -> Game {
        let mut game = Game::new(&options());
        game.begin_level();
        game
    }

    #[test]
    fn music_pauses_for_a_film_and_comes_back() {
        // A film carries its own soundtrack, so neither loop plays over it.
        assert_eq!(wanted_track(true, true, false), Some(Track::Menu));
        assert_eq!(wanted_track(true, false, false), Some(Track::Dungeon));
        assert_eq!(wanted_track(true, false, true), None);
        assert_eq!(wanted_track(true, true, true), None);
        // SOUND off silences both, with or without a film.
        assert_eq!(wanted_track(false, false, false), None);
        assert_eq!(wanted_track(false, true, true), None);
    }

    #[test]
    fn spaced_palette_names_use_both_lines() {
        assert_eq!(palette_lines("IMP"), vec!["IMP"]);
        assert_eq!(palette_lines("SKELETON"), vec!["SKELETON"]);
        assert_eq!(palette_lines("BLACK KNIGHT"), vec!["BLACK", "KNIGHT"]);
        assert_eq!(palette_lines("TRAINING ROOM"), vec!["TRAINING", "ROOM"]);
        // A single long word has no space to break on and still truncates.
        assert_eq!(palette_lines("SALAMANDER"), vec!["SALAM.."]);
    }

    /// The status strip shows the army against what the portals support, so
    /// the ceiling a summon is refused at is visible before the refusal.
    #[test]
    fn the_army_line_shows_the_portal_ceiling() {
        assert_eq!(army_label(7, 0), "7", "no portal claims no ceiling");
        assert_eq!(army_label(7, 15), "7/15");
        assert_eq!(army_label(15, 15), "15/15");
    }

    /// The generated pack is looked up by key, and a set the pack does not
    /// carry simply leaves that lookup empty so the fallback stays in place.
    #[test]
    fn the_art_pack_loads_sprites_by_key() {
        let root = std::env::temp_dir().join(format!("freedkii-art-pack-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("creatures")).unwrap();
        let mut frame = Framebuffer::new(8, 8);
        for pixel in frame.pixels.iter_mut() {
            *pixel = [10, 200, 30, 255];
        }
        fs::write(
            root.join("creatures").join("imp.png"),
            freedkii_render::png_bytes(&frame),
        )
        .unwrap();

        let pack = ArtPack::load_from(&root).expect("a pack with one sprite loads");
        let imp = pack.creature_art(CreatureKind::Imp).expect("imp sprite");
        assert_eq!((imp.width, imp.height), (8, 8));
        assert_eq!(imp.pixels[0], [10, 200, 30, 255]);
        assert!(pack.creature_art(CreatureKind::Goblin).is_none());
        assert!(pack.tile_art(Tile::Rock).is_none());
        assert!(ArtPack::load_from(&root.join("absent")).is_none());

        fs::remove_dir_all(&root).unwrap();
    }

    /// The pack lookup reaches the front end and the panel icons, which are
    /// keyed by set and file name like everything else.
    #[test]
    fn the_pack_carries_the_front_end_and_panel_icons() {
        let root = std::env::temp_dir().join(format!("freedkii-front-pack-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut frame = Framebuffer::new(8, 8);
        for pixel in frame.pixels.iter_mut() {
            *pixel = [200, 30, 30, 255];
        }
        for set in ["front", "icon_tab"] {
            fs::create_dir_all(root.join(set)).unwrap();
        }
        fs::write(
            root.join("front").join("logo.png"),
            freedkii_render::png_bytes(&frame),
        )
        .unwrap();
        fs::write(
            root.join("icon_tab").join("rooms.png"),
            freedkii_render::png_bytes(&frame),
        )
        .unwrap();

        let pack = ArtPack::load_from(&root).expect("the pack loads");
        assert!(pack.sprite("front.logo").is_some());
        assert!(pack.sprite("front.title").is_none());
        assert!(pack.tab_icon(Mode::Rooms).is_some());
        assert!(pack.tab_icon(Mode::Spells).is_none());

        fs::remove_dir_all(&root).unwrap();
    }

    /// The port's own face covers every printable ASCII character, so the
    /// interface never depends on a shipped `.bf4` file.
    #[test]
    fn the_own_face_draws_every_ascii_glyph() {
        let face = font_face::face(1);
        assert_eq!(face.line_height, 8);
        for code in 32..127u8 {
            let glyph = face.glyph(code as char).expect("a glyph for every character");
            assert_eq!(glyph.advance, 6, "one pixel of spacing after every glyph");
            let inked = glyph.alpha.iter().any(|alpha| *alpha > 0);
            assert_eq!(inked, code != b' ', "only the space is blank");
        }
        let large = font_face::face(3);
        assert_eq!(large.line_height, 24);
        assert_eq!(large.glyph('A').unwrap().advance, 18);
    }

    /// Every front-end page draws its own content, so a page whose art or
    /// layout broke shows up here rather than as a blank screen.
    #[test]
    fn every_menu_page_draws_its_content() {
        let mut game = Game::new(&options());
        for page in [MenuPage::Main, MenuPage::Levels, MenuPage::Map] {
            game.menu = Some(Menu {
                page,
                maps: Vec::new(),
            });
            let canvas = game.draw();
            let inked = canvas
                .pixels
                .iter()
                .filter(|pixel| pixel[0] as u32 + pixel[1] as u32 + pixel[2] as u32 > 30)
                .count();
            assert!(inked > 200_000, "{page:?} draws its art, not a blank screen");
            if let Ok(dir) = std::env::var("FREEDKII_DUMP_MENUS") {
                let frame = Framebuffer {
                    width: canvas.width as usize,
                    height: canvas.height as usize,
                    pixels: canvas.pixels.clone(),
                };
                let _ = fs::write(
                    std::path::Path::new(&dir).join(format!("{page:?}.png")),
                    freedkii_render::png_bytes(&frame),
                );
            }
        }
    }

    #[test]
    fn the_opening_briefing_holds_the_level_until_dismissed() {
        let mut game = Game::new(&options());
        assert!(game.showing_briefing());
        let tick = game.world.tick;
        game.update(0.5);
        assert_eq!(game.world.tick, tick, "the level waits behind the briefing");
        assert!(
            !game.world.script_state.transition_ended,
            "condition 72 waits for the front end"
        );
        let frame = game.draw();
        let pixel = |x: i32, y: i32| frame.pixels[(y * LOGICAL_W + x) as usize];
        // The shipped hall is dimmed so heavily that only its shadows show;
        // either way the dungeon itself is hidden.
        let backdrop = pixel(10, VIEW_Y + VIEW_H / 2);
        assert!(
            backdrop[..3].iter().all(|channel| *channel < 30),
            "the briefing covers the dungeon view, got {backdrop:?}"
        );
        assert!(game.key("h"), "a key dismisses the briefing");
        assert!(!game.showing_briefing());
        assert!(game.world.script_state.transition_ended);
        game.update(0.5);
        assert!(game.world.tick > tick, "the level runs after it");
    }

    #[test]
    fn a_subtitle_box_sits_above_the_command_bar_until_it_expires() {
        let mut game = game();
        let text = "Observe. Red flowers float above your imps.".to_string();
        game.subtitle = Some((text.clone(), Instant::now() + Duration::from_secs(3)));
        let frame = game.draw();
        let pixel = |x: i32, y: i32| frame.pixels[(y * LOGICAL_W + x) as usize];
        let message = fit(&text, 110);
        let width = ((message.chars().count() as i32 * 8) + 24).min(LOGICAL_W - 40);
        let x = (LOGICAL_W - width) / 2;
        let y = VIEW_Y + VIEW_H - 64;
        assert_eq!(pixel(x + 1, y + 1), [12, 9, 7, 235], "subtitle backdrop");

        game.subtitle = Some((text, Instant::now() - Duration::from_secs(1)));
        let frame = game.draw();
        let pixel = |x: i32, y: i32| frame.pixels[(y * LOGICAL_W + x) as usize];
        assert_ne!(
            pixel(x + 1, y + 1),
            [12, 9, 7, 235],
            "an expired line leaves no box"
        );
    }

    #[test]
    fn isometric_projection_round_trips_at_every_zoom() {
        let mut game = game();
        for zoom in 0..ZOOMS.len() {
            game.zoom = zoom;
            game.cam_x = 21.0;
            game.cam_y = 11.0;
            for (x, y) in [(0, 0), (5, 7), (39, 23), (12, 0), (0, 12)] {
                let (px, py) = game.tile_centre(x, y);
                assert_eq!(
                    game.screen_to_tile(px, py),
                    (x, y),
                    "tile {x},{y} zoom {zoom}"
                );
            }
        }
    }

    /// Action 30 raises the health flower over the Keeper's creatures for the
    /// authored number of seconds; nothing else on the frame changes.
    #[test]
    fn the_scripted_health_flower_is_drawn_over_the_keepers_creatures() {
        if find_wad("Meshes.WAD").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let mut game = game();
        assert!(game.key("h"), "a key dismisses the briefing");
        game.update(0.5);
        let before = game.draw();
        game.world.script_state.health_flower = 60 * freedkii_core::TICKS_PER_SECOND;
        let after = game.draw();
        let changed = before
            .pixels
            .iter()
            .zip(after.pixels.iter())
            .filter(|(left, right)| left != right)
            .count();
        assert!(
            changed > 20,
            "the health flowers changed only {changed} pixels"
        );
    }

    /// Action 42 marks the thing whose tree fired it; the frame draws a gold
    /// objective arrow over that thing.
    #[test]
    fn the_scripted_objective_marker_is_drawn_over_the_marked_thing() {
        if find_wad("Meshes.WAD").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let mut game = game();
        assert!(game.key("h"), "a key dismisses the briefing");
        game.update(0.5);
        let before = game.draw();
        let id = game.world.creatures[0].id;
        game.world
            .script_state
            .objective_marks
            .push((Subject::Creature(id), 1));
        let after = game.draw();
        let changed = before
            .pixels
            .iter()
            .zip(after.pixels.iter())
            .filter(|(left, right)| left != right)
            .count();
        assert!(
            changed > 20,
            "the objective marker changed only {changed} pixels"
        );
    }

    /// An action point is a thing, so its own chain can mark the point, and
    /// the frame raises the same arrow over the point's centre.
    #[test]
    fn the_scripted_objective_marker_is_drawn_over_a_marked_action_point() {
        if find_wad("Meshes.WAD").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let mut game = game();
        assert!(game.key("h"), "a key dismisses the briefing");
        game.update(0.5);
        let before = game.draw();
        let at = game.world.heart_at;
        let mut script = freedkii_core::script::Script::new();
        script.action_points.insert(4, (at, at));
        game.world.install_script(script);
        game.world
            .script_state
            .objective_marks
            .push((Subject::ActionPoint(4), 3));
        let after = game.draw();
        let changed = before
            .pixels
            .iter()
            .zip(after.pixels.iter())
            .filter(|(left, right)| left != right)
            .count();
        assert!(
            changed > 20,
            "the action point marker changed only {changed} pixels"
        );
    }

    #[test]
    fn a_frame_draws_the_hud_and_the_dungeon() {
        let game = game();
        let frame = game.draw();
        assert_eq!(frame.width, LOGICAL_W);
        assert_eq!(frame.height, LOGICAL_H);
        let pixel = |x: i32, y: i32| frame.pixels[(y * LOGICAL_W + x) as usize];
        // Top strip and bottom bar are masked over the world.
        assert_ne!(pixel(4, 4), VOID);
        assert_ne!(pixel(4, LOGICAL_H - 4), VOID);
        // The isometric heart room is visible in the middle of the view.
        let unique = frame.pixels.iter().filter(|pixel| **pixel != VOID).count();
        assert!(unique > LOGICAL_W as usize * 200);
    }

    #[test]
    fn the_widescreen_action_gives_the_realm_the_whole_window() {
        let mut game = game();
        let normal = game.draw();
        let pixel =
            |frame: &Canvas, x: i32, y: i32| frame.pixels[(y * LOGICAL_W + x) as usize];
        let top = pixel(&normal, 4, 4);
        let bottom = pixel(&normal, 4, LOGICAL_H - 4);
        assert_ne!(top, VOID, "the status strip is drawn");
        assert_ne!(bottom, VOID, "the command bar is drawn");

        game.world.script_state.widescreen = true;
        let wide = game.draw();
        assert_ne!(
            pixel(&wide, 4, 4),
            top,
            "the status strip makes way"
        );
        assert_ne!(
            pixel(&wide, 4, LOGICAL_H - 4),
            bottom,
            "the command bar makes way"
        );
        // The view now reaches the top of the window.
        assert_ne!(
            pixel(&wide, LOGICAL_W / 2, 4),
            VOID,
            "the realm covers the top row"
        );
    }

    #[test]
    fn the_dig_tool_shows_the_hovered_walls_health() {
        let mut game = game();
        game.mode = Mode::Dig;
        let rock = game
            .world
            .grid
            .find_nearest(game.world.heart_at, Tile::Rock)
            .expect("rock beside the heart");
        let max = freedkii_core::wall_max_for_code(game.world.grid.terrain_code(rock.0, rock.1));
        game.hover = Some(rock);
        assert_eq!(
            game.dig_detail(),
            format!("ROCK {max}/{max} WALL  CLICK TO DIG")
        );
        game.world.grid.weaken_wall(rock.0, rock.1, 60);
        assert_eq!(
            game.dig_detail(),
            format!("ROCK {}/{max} WALL  CLICK TO DIG", max - 60),
            "the line follows the wall down"
        );
        game.hover = None;
        assert!(game.dig_detail().contains("Click rock"), "the hint stands in");
    }

    #[test]
    fn a_wall_under_the_picks_shows_its_health_on_the_map() {
        let mut game = game();
        let rock = game
            .world
            .grid
            .find_nearest(game.world.heart_at, Tile::Rock)
            .expect("rock beside the heart");
        assert_eq!(
            game.wall_health_label(rock.0, rock.1),
            None,
            "a whole wall carries no number"
        );
        let max = freedkii_core::wall_max_for_code(game.world.grid.terrain_code(rock.0, rock.1));
        game.world.grid.weaken_wall(rock.0, rock.1, 60);
        assert_eq!(
            game.wall_health_label(rock.0, rock.1),
            Some((max - 60).to_string()),
            "the map number follows the wall down"
        );
        let open = game.world.heart_at;
        assert_eq!(
            game.wall_health_label(open.0, open.1),
            None,
            "only walls carry a number"
        );
    }

    #[test]
    fn a_scripted_slaps_limit_is_shown() {
        let mut game = game();
        let before = game.draw();
        game.world.script_state.slap_limit = 2;
        let after = game.draw();
        let changed = (5..45).any(|y| {
            (1000..1220).any(|x| {
                let at = (y * LOGICAL_W + x) as usize;
                before.pixels[at] != after.pixels[at]
            })
        });
        assert!(changed, "the remaining slaps are drawn in the status strip");
    }

    #[test]
    fn gold_can_be_carried_and_banked() {
        let mut game = game();
        let (hx, hy) = game.world.heart_at;
        let at = [(hx + 1, hy), (hx - 1, hy), (hx, hy + 1), (hx, hy - 1)]
            .into_iter()
            .find(|(x, y)| matches!(game.world.grid.get(*x, *y), Some(tile) if tile.is_walkable()))
            .expect("a walkable tile beside the heart");
        game.world.gold_piles.push(GoldPile { at, amount: 500 });
        game.hover = Some(at);
        assert!(game.key("h"));
        assert!(
            matches!(game.carried, Some(Carried::Gold(500))),
            "the Hand lifts the whole pile"
        );
        assert!(game.world.gold_piles.is_empty());

        let target = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .map(|(dx, dy)| (at.0 + dx, at.1 + dy))
            .find(|(x, y)| matches!(game.world.grid.get(*x, *y), Some(tile) if tile.is_walkable()))
            .expect("a free tile beside the pile");
        game.hover = Some(target);
        assert!(game.key("h"));
        assert!(game.carried.is_none());
        assert!(
            game.world
                .gold_piles
                .iter()
                .any(|pile| pile.at == target && pile.amount == 500),
            "dropping it on the floor leaves a pile"
        );

        let before = game.world.gold;
        game.hover = Some(target);
        assert!(game.key("h"));
        game.world.grid.set(target.0, target.1, Tile::Treasury);
        game.hover = Some(target);
        assert!(game.key("h"));
        assert_eq!(game.world.gold, before + 500, "a treasury banks the pile");
        assert!(game.world.gold_piles.is_empty());
    }

    #[test]
    fn a_creature_can_be_carried_and_dropped() {
        let mut game = game();
        let (id, at) = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.kind != CreatureKind::Imp)
            .map(|creature| (creature.id, creature.at))
            .expect("a starting warlock");
        game.hover = Some(at);
        assert!(game.key("h"));
        assert!(game.carried.is_some());
        assert!(!game
            .world
            .creatures
            .iter()
            .any(|creature| creature.id == id));

        let target = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .into_iter()
            .map(|(dx, dy)| (at.0 + dx, at.1 + dy))
            .find(|(x, y)| {
                matches!(game.world.grid.get(*x, *y), Some(tile) if tile.is_walkable())
                    && game.world.creature_at((*x, *y)).is_none()
                    && !game.world.heroes.iter().any(|hero| hero.at == (*x, *y))
            })
            .expect("a free tile beside the creature");
        game.hover = Some(target);
        assert!(game.key("h"));
        assert!(game.carried.is_none());
        let dropped = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.id == id)
            .expect("the dropped creature");
        assert_eq!(dropped.at, target);
    }

    #[test]
    fn a_creature_dropped_in_the_temple_is_a_sacrifice() {
        let mut game = game();
        game.world.creatures.clear();
        game.world.grid.set(5, 5, Tile::Temple);
        game.world.grid.set(6, 5, Tile::Temple);
        game.world.set_sacrifices(&[SacrificeRecipe {
            items: [
                SacrificeItem::creature(CreatureKind::Vampire),
                SacrificeItem::creature(CreatureKind::Vampire),
                SacrificeItem::default(),
            ],
            reward: SACRIFICE_REWARD_CREATURE,
            reward_id: 3,
            speech: 20,
        }]);
        for (id, at) in [(1, (4, 5)), (2, (7, 5))] {
            game.world
                .creatures
                .push(Creature::new(id, CreatureKind::Vampire, at));
        }

        game.hover = Some((4, 5));
        assert!(game.key("h"));
        game.hover = Some((5, 5));
        assert!(game.key("h"));
        assert_eq!(game.world.temple_offerings(), 1);
        assert!(game
            .toast
            .as_ref()
            .is_some_and(|(text, _)| text.contains("holds")));

        game.hover = Some((7, 5));
        assert!(game.key("h"));
        game.hover = Some((6, 5));
        assert!(game.key("h"));
        assert!(!game
            .world
            .creatures
            .iter()
            .any(|creature| creature.kind == CreatureKind::Vampire));
        assert!(game
            .world
            .creatures
            .iter()
            .any(|creature| creature.kind == CreatureKind::BileDemon));
    }

    #[test]
    fn the_temple_panel_lists_recipes_and_offerings() {
        let mut game = game();
        game.world.creatures.clear();
        game.world.grid.set(5, 5, Tile::Temple);
        game.world.set_sacrifices(&[
            SacrificeRecipe {
                items: [
                    SacrificeItem::creature(CreatureKind::Vampire),
                    SacrificeItem::creature(CreatureKind::Vampire),
                    SacrificeItem::default(),
                ],
                reward: SACRIFICE_REWARD_CREATURE,
                reward_id: 3,
                speech: 0,
            },
            SacrificeRecipe {
                items: [
                    SacrificeItem::creature(CreatureKind::Imp),
                    SacrificeItem::creature(CreatureKind::Imp),
                    SacrificeItem::creature(CreatureKind::Imp),
                ],
                reward: SACRIFICE_REWARD_OBJECT,
                reward_id: i32::from(TempleReward::ManaBoost.object_id()),
                speech: 0,
            },
        ]);
        game.world
            .creatures
            .push(Creature::new(1, CreatureKind::Vampire, (5, 4)));
        let lines = temple_recipe_lines(&game.world);
        assert!(lines.iter().any(|line| line == "2 x VAMPIRE  ->  BILE DEMON"));
        assert!(lines.iter().any(|line| line == "3 x IMP  ->  MANA BOOST"));

        // The camera is centred on the temple, so its tile is under the
        // middle of the view; a left click opens the panel.
        game.cam_x = 5.0;
        game.cam_y = 5.0;
        let (px, py) = game.tile_centre(5, 5);
        game.press(px, py, Click::Left);
        assert_eq!(game.temple_panel, Some((5, 5)));

        let close = temple_close_rect(lines.len());
        game.press(close.x + 4, close.y + 4, Click::Left);
        assert!(game.temple_panel.is_none());
    }

    /// Clicking a map special runs it, and a captive can be carried from its
    /// prison into the temple to fill a hero recipe slot.
    #[test]
    fn a_special_pickup_and_a_captive_can_be_used() {
        let mut game = game();
        game.world.creatures.clear();
        game.world.grid.set(5, 5, Tile::Floor);
        game.world.specials.push(PlacedSpecial {
            at: (5, 5),
            object_id: 124,
        });
        game.cam_x = 5.0;
        game.cam_y = 5.0;
        let (px, py) = game.tile_centre(5, 5);
        game.press(px, py, Click::Left);
        assert!(game.world.specials.is_empty());
        assert_eq!(
            game.world
                .creatures
                .iter()
                .filter(|creature| creature.kind == CreatureKind::Imp)
                .count(),
            freedkii_core::TEMPLE_RECEIVE_IMPS as usize,
            "Receive Imps brings variable 188's ten arrivals"
        );

        game.world.grid.set(6, 6, Tile::Temple);
        game.world.prisoners.push(Prisoner {
            kind: HeroKind::Dwarf,
            at: (4, 4),
            progress: 0,
        });
        game.hover = Some((4, 4));
        game.toggle_carry();
        assert!(matches!(game.carried, Some(Carried::Prisoner(_))));
        let dwarf = SacrificeItem {
            kind: SACRIFICE_CREATURE,
            id: HeroKind::Dwarf.kwd_index(),
        };
        game.world.set_sacrifices(&[SacrificeRecipe {
            items: [dwarf, dwarf, SacrificeItem::default()],
            reward: SACRIFICE_REWARD_OBJECT,
            reward_id: i32::from(TempleReward::ManaBoost.object_id()),
            speech: 0,
        }]);
        game.world.prisoners.push(Prisoner {
            kind: HeroKind::Dwarf,
            at: (6, 6),
            progress: 0,
        });
        game.world.mana = 0;
        game.drop_carried((6, 6));
        assert!(game.world.prisoners.is_empty(), "the recipe consumed both");
        assert!(
            game.world.mana > 0,
            "the Mana Boost recipe was paid to the Keeper"
        );
    }

    #[test]
    fn possession_takes_and_releases_a_creature() {
        let mut game = game();
        let (id, at) = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.kind != CreatureKind::Imp)
            .map(|creature| (creature.id, creature.at))
            .expect("a starting warlock");
        let follower = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.id != id)
            .map(|creature| (creature.id, creature.at))
            .expect("another creature to follow");
        game.hover = Some(at);
        assert!(game.key("v"));
        assert_eq!(game.possessed, Some(id));
        assert_eq!(game.world.script_state.keeper_spell_casts(2), 1);
        assert_eq!((game.cam_x, game.cam_y), (at.0 as f64, at.1 as f64));

        // Manual 15.3.1: the group-select key, then a click on a creature.
        assert!(game.key("7"));
        assert!(game.group_select);
        game.add_to_possessed_group(follower.1);
        assert!(game.world.group.contains(&follower.0));
        assert_eq!(game.world.group_count(), 1);

        // Leaving possession disbands the party and releases the key mode.
        assert!(game.release_possession());
        assert_eq!(game.possessed, None);
        assert!(!game.group_select);
        assert_eq!(game.world.group_count(), 0);
    }

    #[test]
    fn possessed_spell_keys_pick_a_row_and_left_click_casts_it() {
        let mut game = game();
        let (id, at) = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.kind != CreatureKind::Imp)
            .map(|creature| (creature.id, creature.at))
            .expect("a starting warlock");
        game.hover = Some(at);
        assert!(game.key("v"));
        assert_eq!(game.possessed, Some(id));
        let mode = game.mode;

        // Manual 15.2: 2/3/4 pick spell rows 0/1/2, 1 picks melee.
        assert!(game.key("2"));
        assert_eq!(game.possessed_spell, Some(0));
        assert_eq!(game.mode, mode, "possessed keys do not change tabs");
        assert!(game.key("3"));
        assert_eq!(game.possessed_spell, Some(1));
        assert!(game.key("4"));
        assert_eq!(game.possessed_spell, Some(2));
        assert!(game.key("7"));
        assert!(game.group_select);
        assert!(game.key("2"));
        assert!(!game.group_select, "picking a spell ends group select");

        // Left-clicking a tile casts the chosen row toward that tile; with
        // no picker target this starts action 15 along the click ray.
        let target = (at.0 + 2, at.1);
        let (px, py) = game.tile_centre(target.0, target.1);
        game.press_with(px, py, Click::Left);
        let caster = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.id == id)
            .unwrap();
        assert!(
            matches!(
                caster.casting,
                Some(freedkii_core::Cast {
                    spell: freedkii_core::CreatureSpell::Fireball,
                    target: freedkii_core::CastTarget::Direction(direction),
                }) if direction != (0, 0)
            ),
            "the click casts the selected spell along its ray"
        );
        assert_eq!(caster.spell_cooldown, 33);

        assert!(game.key("1"));
        assert_eq!(game.possessed_spell, None);
        assert_eq!(game.mode, mode);
        assert!(game.release_possession());
        assert_eq!(game.possessed_spell, None);
    }

    #[test]
    fn clicking_an_enemy_while_possessing_names_the_group_target() {
        // The click handler's attack path (`0x5083e0`): an enemy cursor
        // stores the thing tag (`player+0x4c3`) with the `0x50b3c0` tick
        // (`+0x4c5`), and the group turns on what the Keeper attacks.
        let mut game = game();
        let (id, at) = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.kind != CreatureKind::Imp)
            .map(|creature| (creature.id, creature.at))
            .expect("a starting warlock");
        game.hover = Some(at);
        assert!(game.key("v"));
        assert_eq!(game.possessed, Some(id));
        let hero_at = (at.0 + 1, at.1);
        game.world.heroes.push(Hero {
            id: 80,
            kind: HeroKind::Knight,
            level: 1,
            at: hero_at,
            facing: (0, -1),
            action_id: 0,
            action_bits: 0,
            action_timer: 0,
            action_flags: 0,
            action_target: (0, 0),
            hp: 1,
            max_hp: 60,
            boss: false,
            damage: 0,
            bounty: 0,
            cooldown: 100_000,
            move_cooldown: 100_000,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
            chicken_timer: 0,
            chicken_original: None,
            turncoat_timer: 0,
            turncoat_player: 0,
            armour_timer: 0,
            invulnerable_timer: 0,
            on_fire_counter: 0,
            on_fire_player: 0,
            lightning_timer: 0,
            purse: 0,
            casino_big_winner_game_tick_remaining: 0,
            casino_big_winner_winnings: 0,
            brain: freedkii_core::message::MessageBrain::default(),
            movement_mode: 0,
            prison_owner: 0,
            combat_pit_fighter: false,
        });
        game.possessed_attack_at(hero_at);
        assert_eq!(
            game.world.possessed_target(),
            Some(PossessedTarget::Hero(80))
        );
        assert!(
            game.world
                .heroes
                .iter()
                .find(|hero| hero.id == 80)
                .is_some_and(|hero| hero.hp <= 0),
            "the possessed creature struck the named target at once"
        );
        game.world.step();
        assert_eq!(
            game.world.possessed_target(),
            None,
            "the order dies with the target"
        );
    }

    #[test]
    fn the_top_bar_names_what_a_rival_is_studying() {
        let mut game = game();
        game.world.rivals.push(freedkii_core::RivalKeeper {
            id: 5,
            name: "Morgana".to_string(),
            personality: 4,
            ai_policy: [0; 4],
            gold: 0,
            mana: 0,
            heart_at: (10, 10),
            heart_hp: 400,
            heart_max: 900,
            killed_by: None,
            portal_pool: freedkii_core::PortalPool::new(),
            portal_walks: Default::default(),
            available_rooms: Vec::new(),
            available_spells: Vec::new(),
            available_traps: Vec::new(),
            available_doors: Vec::new(),
            research_order: vec![ResearchStep {
                target: ResearchTarget::Spell(Spell::Heal),
                points: 100,
            }],
            research_step: 0,
            research_progress: 25,
        });
        let line = game.rival_status_line().expect("a rival is studying");
        assert!(line.contains("MORGANA"), "{line}");
        assert!(line.contains("HEAL 25%"), "{line}");
        // The map puts the same step over that rival's heart.
        assert_eq!(
            game.rival_study_labels(),
            vec![((10, 10), "MORGANA: HEAL 25%".to_string())]
        );
        // A fallen Keeper's library studies nothing.
        game.world.rivals[0].heart_hp = 0;
        assert!(game.rival_status_line().is_none());
        assert!(game.rival_study_labels().is_empty());
    }

    #[test]
    fn the_top_bar_names_the_side_that_felled_a_rival() {
        let mut game = game();
        game.world.rivals.push(freedkii_core::RivalKeeper {
            id: 5,
            name: "Morgana".to_string(),
            personality: 4,
            ai_policy: [0; 4],
            gold: 0,
            mana: 0,
            heart_at: (10, 10),
            heart_hp: 0,
            heart_max: 900,
            killed_by: Some(2),
            portal_pool: freedkii_core::PortalPool::new(),
            portal_walks: Default::default(),
            available_rooms: Vec::new(),
            available_spells: Vec::new(),
            available_traps: Vec::new(),
            available_doors: Vec::new(),
            research_order: Vec::new(),
            research_step: 0,
            research_progress: 0,
        });
        let line = game.rival_status_line().expect("a felled rival is named");
        assert!(line.contains("MORGANA: FELLED BY WILD CREATURES"), "{line}");
        // A killer word naming no side in this realm says nothing.
        game.world.rivals[0].killed_by = Some(9);
        assert!(game.rival_status_line().is_none());
    }

    #[test]
    fn a_researchable_slot_reports_the_librarys_progress() {
        let mut game = game();
        game.world.set_available_spells(&[]);
        game.world.set_available_traps(&[]);
        game.world.set_research_order(vec![
            ResearchStep {
                target: ResearchTarget::Spell(Spell::Heal),
                points: 20,
            },
            ResearchStep {
                target: ResearchTarget::Trap(TrapKind::Spike),
                points: 40,
            },
        ]);
        game.world.add_research_points(5);
        assert_eq!(
            game.withheld(ResearchTarget::Spell(Spell::Heal)),
            "  RESEARCH 25%"
        );
        assert_eq!(
            game.withheld(ResearchTarget::Trap(TrapKind::Spike)),
            "  RESEARCH QUEUED"
        );
        assert_eq!(
            game.withheld(ResearchTarget::Room(RoomKind::Library)),
            "  NOT OFFERED HERE",
            "a room the realm hides is not research"
        );
    }

    #[test]
    fn tabs_select_palettes_and_workshop_entries() {
        let mut game = game();
        let rooms = mode_rect(1);
        game.press(rooms.x + 4, rooms.y + 4, Click::Left);
        assert_eq!(game.mode, Mode::Rooms);
        let palette = palette_rect(2);
        game.press(palette.x + 4, palette.y + 4, Click::Left);
        assert_eq!(game.room_index, 2);
        assert_eq!(
            game.world
                .script_state
                .gui_button_presses(1, RoomKind::ALL[2].kwd_index()),
            1,
            "selecting a room reports its Rooms.kwd record"
        );

        let spells = mode_rect(2);
        game.press(spells.x + 4, spells.y + 4, Click::Left);
        let palette = palette_rect(5);
        game.press(palette.x + 4, palette.y + 4, Click::Left);
        assert_eq!(game.spell_index, 5);
        assert_eq!(
            game.world
                .script_state
                .gui_button_presses(5, Spell::ALL[5].kwd_index()),
            1,
            "selecting a spell reports its KeeperSpells.kwd record"
        );

        let workshop = mode_rect(3);
        game.press(workshop.x + 4, workshop.y + 4, Click::Left);
        assert_eq!(game.mode, Mode::Workshop);
        let door = palette_rect(TrapKind::ALL.len());
        game.press(door.x + 4, door.y + 4, Click::Left);
        assert_eq!(game.workshop_index, TrapKind::ALL.len());
        assert_eq!(
            game.world
                .script_state
                .gui_button_presses(3, DoorKind::ALL[0].kwd_index()),
            1,
            "selecting a door reports its Doors.kwd record"
        );
    }

    #[test]
    fn dragging_in_dig_mode_tags_an_area_instead_of_building() {
        let mut game = game();
        let rock = game
            .world
            .grid
            .find_nearest(game.world.heart_at, freedkii_core::Tile::Rock)
            .expect("rock beside the heart");
        game.cam_x = rock.0 as f64;
        game.cam_y = rock.1 as f64;
        game.mode = Mode::Dig;
        // `pick_tile` reads the pointer six logical pixels above the tile
        // centre it is drawn at, so press where a player would aim.
        let (px, py) = game.tile_centre(rock.0, rock.1);
        let (qx, qy) = game.tile_centre(rock.0 + 1, rock.1);
        game.press(px, py + 6, Click::Left);
        game.release(qx, qy + 6);
        assert!(
            game.world.dig_orders.contains(&rock),
            "the tagged rock is queued for the imps"
        );
        assert!(
            game.world
                .dig_orders
                .iter()
                .all(|(x, y)| { *x >= rock.0 && *x <= rock.0 + 1 && *y == rock.1 }),
            "the drag tags a rectangle, not one tile"
        );
        assert!(game.toast.is_none(), "a tag is not a failed build");
    }

    #[test]
    fn the_palette_builds_a_bridge_across_water() {
        let mut game = game();
        game.world.gold += 1000;
        let at = game
            .world
            .grid
            .find_nearest(game.world.heart_at, Tile::Rock)
            .expect("rock beside the heart");
        game.world.grid.set(at.0, at.1, Tile::Water);
        game.mode = Mode::Rooms;
        game.room_index = RoomKind::ALL
            .iter()
            .position(|room| *room == RoomKind::WoodenBridge)
            .expect("the palette offers bridges");
        game.cam_x = at.0 as f64;
        game.cam_y = at.1 as f64;
        let (px, py) = game.tile_centre(at.0, at.1);
        game.press(px, py + 6, Click::Left);
        game.release(px, py + 6);
        assert_eq!(
            game.world.grid.get(at.0, at.1),
            Some(Tile::WoodenBridge),
            "a wooden bridge spans the water"
        );
        assert!(game.toast.is_none(), "{:?}", game.toast);
    }

    #[test]
    fn a_tagged_tile_keeps_a_marker_on_screen() {
        let mut game = game();
        let rock = game
            .world
            .grid
            .find_nearest(game.world.heart_at, Tile::Rock)
            .expect("rock beside the heart");
        game.cam_x = rock.0 as f64;
        game.cam_y = rock.1 as f64;
        assert_eq!(game.world.dig_area(rock.0, rock.1, rock.0, rock.1), 1);
        let frame = game.draw();
        let pixel = |x: i32, y: i32| frame.pixels[(y * LOGICAL_W + x) as usize];
        let (cx, cy) = game.tile_centre(rock.0, rock.1);
        let (_, half_h) = game.half_size();
        let top = cy - game.tile_height(Tile::Rock);
        let marker_half = (half_h / 2).max(2);
        assert_eq!(
            pixel(cx, top - marker_half),
            GOLD,
            "the tag marker's top point is drawn"
        );
    }

    #[test]
    fn a_flashed_action_point_pulses_on_the_map() {
        let mut game = game();
        let mut script = freedkii_core::script::Script::new();
        script.action_points.insert(9, ((4, 4), (4, 4)));
        game.world.script = Some(script);
        game.world.script_state.revealed.push(9);
        game.cam_x = 4.0;
        game.cam_y = 4.0;
        let frame = game.draw();
        let pixel = |x: i32, y: i32| frame.pixels[(y * LOGICAL_W + x) as usize];
        let (cx, cy) = game.tile_centre(4, 4);
        let (_, half_h) = game.half_size();
        let tile = game.world.grid.get(4, 4).unwrap_or(Tile::Rock);
        let top = cy - game.tile_height(tile);
        assert_eq!(
            pixel(cx, top - half_h),
            FLASH,
            "the flashed area's corner is drawn"
        );
    }

    #[test]
    fn a_flashed_palette_button_pulses() {
        let mut game = game();
        game.mode = Mode::Rooms;
        let record = RoomKind::ALL[2].kwd_index();
        game.world.script_state.flashed_buttons = vec![(1, record)];
        let frame = game.draw();
        let pixel = |x: i32, y: i32| frame.pixels[(y * LOGICAL_W + x) as usize];
        let tab = mode_rect(1);
        assert_eq!(pixel(tab.x, tab.y), FLASH, "the room tab pulses");
        let entry = palette_rect(2);
        assert_eq!(pixel(entry.x, entry.y), FLASH, "the room button pulses");
    }

    #[test]
    fn a_script_camera_move_centres_the_viewport_once() {
        let mut game = game();
        game.world.script_state.camera_target = Some((7, 9));
        // An id no shipped `Paths.WAD` uses: the move is still consumed and
        // the camera stays on the action point rather than on the heart.
        game.world.script_state.camera_path = Some((199, 3, true));
        game.world.script_state.camera_rotation = Some((180, 4000));
        game.update(0.2);
        assert_eq!((game.cam_x, game.cam_y), (7.0, 9.0));
        assert_eq!(game.world.script_state.camera_target, None);
        assert_eq!(game.world.script_state.camera_path, None);
        assert_eq!(game.world.script_state.camera_rotation, None);
        let (toast, _) = game.toast.as_ref().expect("the turn is reported");
        assert!(toast.contains("180 degrees"), "{toast}");
    }

    /// Two keyframes 30 tiles apart in the retail `.KCS` layout.
    fn camera_path_bytes(positions: &[[f32; 3]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&(positions.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&[0u8; 12]);
        for position in positions {
            for value in position
                .iter()
                .copied()
                .chain([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0])
                .chain([1.0, 12000.0])
            {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes
    }

    #[test]
    fn an_intro_camera_path_starts_seven_frames_in() {
        if find_wad("Paths.WAD").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let mut game = game();
        game.begin_camera_path(66, 1, true);
        let flight = game.camera_flight.as_ref().expect("intro path 66 exists");
        assert_eq!(flight.frame, freedkii_wad::kcs::CREATURE_INTRO_START);
        assert_eq!(flight.fraction, freedkii_wad::kcs::START_FRACTION);
    }

    #[test]
    fn a_camera_path_plays_thirty_keyframes_a_second() {
        let mut game = game();
        let path = freedkii_wad::kcs::CameraPath::parse(&camera_path_bytes(&[
            [0.0, 0.0, 0.0],
            [30.0, 0.0, 0.0],
        ]))
        .unwrap();
        game.camera_flight = Some(CameraFlight {
            path,
            frame: 0,
            fraction: 0.0,
            anchor: (10.0, 20.0),
        });
        game.update(1.0 / 60.0);
        assert!((game.cam_x - 25.5).abs() < 1e-6, "{}", game.cam_x);
        assert!((game.cam_y - 20.5).abs() < 1e-6, "{}", game.cam_y);
        game.update(1.0 / 60.0);
        assert!((game.cam_x - 40.5).abs() < 1e-6, "{}", game.cam_x);
        assert!(game.camera_flight.is_none(), "the last frame ends the path");
    }

    #[test]
    fn a_script_speed_change_sets_the_speed_button_once() {
        let mut game = game();
        game.world.script_state.speed = Some(1);
        game.update(0.2);
        assert_eq!(game.speed_index, 1);
        assert_eq!(game.world.script_state.speed, None);
    }

    #[test]
    fn minimap_click_moves_the_camera_onto_the_map() {
        let mut game = game();
        let (cx, cy) = minimap_centre();
        game.press(cx, cy, Click::Left);
        assert!(game.cam_x > 0.0 && game.cam_x < game.world.grid.width() as f64);
        assert!(game.cam_y > 0.0 && game.cam_y < game.world.grid.height() as f64);
    }

    #[test]
    fn a_bile_demon_arms_and_cancels_dwarf_chucking_with_key_five() {
        let mut game = game();
        let (id, at) = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.kind != CreatureKind::Imp)
            .map(|creature| (creature.id, creature.at))
            .expect("a starting creature");
        for creature in &mut game.world.creatures {
            if creature.id == id {
                creature.kind = CreatureKind::BileDemon;
            }
        }
        game.hover = Some(at);
        assert!(game.key("v"));
        assert!(game.key("5"));
        assert!(game.possessed_chuck);
        assert!(game.key("2"));
        assert!(!game.possessed_chuck, "a spell row ends the aim mode");
        assert!(game.key("5"));
        assert!(game.possessed_chuck);
        assert!(game.key("5"));
        assert!(!game.possessed_chuck);
    }

    #[test]
    fn possessed_ability_keys_toggle_sniper_bat_and_hypnotise() {
        let mut game = game();
        let (id, at) = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.kind != CreatureKind::Imp)
            .map(|creature| (creature.id, creature.at))
            .expect("a starting creature");
        for creature in &mut game.world.creatures {
            if creature.id == id {
                creature.kind = CreatureKind::DarkElf;
                creature.facing = (1, 0);
            }
        }
        game.hover = Some(at);
        assert!(game.key("v"));
        assert!(game.key("5"));
        let caster = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.id == id)
            .unwrap();
        assert!(caster.sniper_mode);
        assert!(game.key("5"));
        assert!(!game
            .world
            .creatures
            .iter()
            .find(|creature| creature.id == id)
            .unwrap()
            .sniper_mode);

        // A Vampire's key 5 is Change into Bat and key 6 is Hypnotise.
        for creature in &mut game.world.creatures {
            if creature.id == id {
                creature.kind = CreatureKind::Vampire;
                creature.owner = 0;
                creature.facing = (1, 0);
            }
        }
        let mut target = Creature::new(9001, CreatureKind::Goblin, (at.0 + 1, at.1));
        target.owner = 1;
        game.world.creatures.push(target);
        assert!(game.key("5"));
        assert!(game
            .world
            .creatures
            .iter()
            .find(|creature| creature.id == id)
            .unwrap()
            .vampire_is_bat);
        assert!(game.key("6"));
        let charmed = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.id == 9001)
            .unwrap();
        assert!(charmed.hypnotised);
        assert_eq!(charmed.owner, 0);
        assert!(game.key("6"));
        let restored = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.id == 9001)
            .unwrap();
        assert!(!restored.hypnotised);
        assert_eq!(restored.owner, 1);
        assert!(game.release_possession());
    }

    #[test]
    fn possessed_controls_run_creep_fire_and_sniper_view() {
        let mut game = game();
        let (id, at) = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.kind != CreatureKind::Imp)
            .map(|creature| (creature.id, creature.at))
            .expect("a starting creature");
        game.hover = Some(at);
        assert!(game.key("v"));
        assert!(game.key_with_modifiers("d", true, false));
        assert_eq!(
            game.world
                .creatures
                .iter()
                .find(|creature| creature.id == id)
                .unwrap()
                .movement_mode,
            1
        );
        assert!(game.key_with_modifiers("a", false, true));
        let caster = game
            .world
            .creatures
            .iter()
            .find(|creature| creature.id == id)
            .unwrap();
        assert!(caster.creeping);
        assert_eq!(caster.movement_mode, 0);
        assert!(game.fire_possessed(), "Space fires instead of pausing");
        let before = game.zoom;
        game.toggle_sniper_view();
        assert!(game.sniper_view);
        assert_eq!(game.zoom, ZOOMS.len() - 1);
        game.toggle_sniper_view();
        assert!(!game.sniper_view);
        assert_eq!(game.zoom, before);
        assert!(game.release_possession());
    }

    /// Ignored by default: opens a real winit window and needs a display.
    /// Run with `DISPLAY=:0 cargo test -p freedkii-gui \
    /// live_possessed_spell_window_smoke -- --ignored --nocapture`.
    #[test]
    #[ignore = "opens a real window; requires DISPLAY"]
    fn live_possessed_spell_window_smoke() {
        struct LiveSmoke {
            app: App,
            phase: u8,
        }
        impl ApplicationHandler for LiveSmoke {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                self.app.resumed(event_loop);
            }
            fn window_event(
                &mut self,
                event_loop: &ActiveEventLoop,
                id: WindowId,
                event: WindowEvent,
            ) {
                if matches!(event, WindowEvent::RedrawRequested) {
                    self.app.present();
                    if self.phase >= 1 {
                        event_loop.exit();
                    }
                } else {
                    self.app.window_event(event_loop, id, event);
                }
            }
            fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
                if self.phase == 0 {
                    self.phase = 1;
                    let game = &mut self.app.game;
                    let (id, at) = game
                        .world
                        .creatures
                        .iter()
                        .find(|creature| creature.kind != CreatureKind::Imp)
                        .map(|creature| (creature.id, creature.at))
                        .expect("a starting creature");
                    game.hover = Some(at);
                    assert!(game.key("v"), "V possesses the hovered creature");
                    assert!(game.key("2"), "2 selects spell slot one");
                    let target = (at.0 + 2, at.1);
                    let (px, py) = game.tile_centre(target.0, target.1);
                    game.press_with(px, py, Click::Left);
                    let casting = game
                        .world
                        .creatures
                        .iter()
                        .find(|creature| creature.id == id)
                        .and_then(|creature| creature.casting);
                    assert!(
                        matches!(
                            casting,
                            Some(freedkii_core::Cast {
                                target: freedkii_core::CastTarget::Direction(_),
                                ..
                            })
                        ),
                        "the click starts action 15"
                    );
                    for _ in 0..34 {
                        game.world.step();
                    }
                    let finished = game
                        .world
                        .creatures
                        .iter()
                        .find(|creature| creature.id == id)
                        .is_some_and(|creature| creature.casting.is_none());
                    assert!(finished, "the wind-up releases the cast");
                }
                if let Some(window) = &self.app.window {
                    window.request_redraw();
                }
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(16),
                ));
                let _ = event_loop;
            }
        }
        // The test harness runs on a worker thread; X11 allows the event
        // loop there with `any_thread`, which is all `DISPLAY=:0` needs.
        let mut builder = EventLoop::builder();
        #[cfg(target_os = "linux")]
        {
            use winit::platform::x11::EventLoopBuilderExtX11;
            builder.with_any_thread(true);
        }
        let event_loop = builder.build().expect("event loop");
        let mut smoke = LiveSmoke {
            app: App::new(options()),
            phase: 0,
        };
        smoke.app.game.begin_level();
        let _ = event_loop.run_app(&mut smoke);
        assert!(smoke.app.fatal.is_none(), "{:?}", smoke.app.fatal);
        assert!(smoke.phase >= 1, "the window smoke pass ran");
    }
}

#[cfg(test)]
mod mesh_tests {
    use super::*;

    /// Every mapped creature name must exist in a retail `Meshes.WAD` and pose.
    /// Set `FREEDKII_DATA` to the install's `Data` directory to run this.
    #[test]
    fn retail_creature_meshes_load_and_draw() {
        let Some(bytes) = find_wad("Meshes.WAD") else {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        };
        let wad = freedkii_wad::Wad::parse(&bytes).unwrap();
        let mut canvas = Canvas::new(240, 200);
        for (kind, name) in CreatureKind::ALL.iter().zip(CREATURE_MESHES) {
            let mesh = MeshArt::load(&wad, name).unwrap_or_else(|| panic!("{name} ({kind:?})"));
            assert!(mesh.anim.frames > 0, "{name} has no frames");
            assert!(mesh.max[2] > mesh.min[2], "{name} has no height");
            assert!(
                mesh.triangles.iter().any(|group| !group.is_empty()),
                "{name} has no triangles"
            );
            // The pose must stay on the canvas and cover some of it.
            draw_mesh(
                &mut canvas,
                &mesh,
                120,
                120,
                creature_colour(*kind),
                96.0,
                0.0,
            );
        }
        for name in HERO_MESHES {
            let mesh = MeshArt::load(&wad, name).unwrap_or_else(|| panic!("{name}"));
            assert!(mesh.max[2] > mesh.min[2], "{name} has no height");
            // A fractional frame exercises the keyframe blend.
            draw_mesh(&mut canvas, &mesh, 120, 120, [210, 210, 210, 255], 96.0, 1.5);
        }
        let covered = canvas.pixels.iter().filter(|p| **p != VOID).count();
        assert!(covered > 2_000, "meshes only covered {covered} pixels");
    }

    /// The world draws the recovered room objects at their own tiles and
    /// offsets, including a Graveyard crypt, rather than hashing furniture
    /// onto room tiles.
    #[test]
    fn room_objects_and_crypts_are_drawn_in_the_world() {
        use freedkii_core::{Grid, Scenario};
        let mut grid = Grid::filled(40, 30, Tile::Floor);
        grid.set(1, 1, Tile::Heart);
        grid.set_owner(1, 1, 3);
        let scenario = Scenario {
            starting_gold: Some(100_000),
            starting_mana: Some(0),
            ..Scenario::default()
        };
        let mut world = World::from_scenario(
            6,
            1,
            Difficulty::Normal,
            grid,
            (1, 1),
            (0, 0),
            scenario,
        );
        world.creatures.clear();
        world.heroes.clear();
        world.chickens.clear();
        world.prisoners.clear();
        world.gold_piles.clear();
        world.portal_gems.clear();
        world.specials.clear();
        world.spellbooks.clear();
        world.crates.clear();
        world.traps.clear();
        world.doors.clear();
        world.dead_bodies.clear();
        world.rolling_boulders.clear();
        world.gold = 1_000_000;
        for room in [
            RoomKind::Graveyard,
            RoomKind::Temple,
            RoomKind::Workshop,
            RoomKind::GuardRoom,
            RoomKind::Casino,
            RoomKind::Prison,
        ] {
            world.make_room_available(room);
        }
        world.build(25, 18, 5, 5, RoomKind::Graveyard).unwrap();
        world.build(31, 18, 5, 5, RoomKind::Temple).unwrap();
        world.build(20, 18, 3, 3, RoomKind::Workshop).unwrap();
        world.build(20, 22, 3, 3, RoomKind::GuardRoom).unwrap();
        world.build(16, 18, 3, 3, RoomKind::Casino).unwrap();
        world.build(16, 22, 3, 3, RoomKind::Prison).unwrap();
        let objects = world.room_objects();
        let crypt = objects
            .iter()
            .find(|object| object.kind == 75)
            .copied()
            .expect("the Graveyard rolls a crypt");
        assert!(objects.iter().any(|object| object.kind == 0x6f));
        assert!(objects.iter().any(|object| object.kind == 0x42));

        let mut game = Game::new(&GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: None,
            movies: false,
            menu: false,
        });
        game.world = world;
        game.begin_level();
        game.cam_x = crypt.at.0 as f64;
        game.cam_y = crypt.at.1 as f64;
        let canvas = game.draw();
        if let Ok(path) = std::env::var("FREEDKII_DUMP_ROOMS") {
            let frame = Framebuffer {
                width: canvas.width as usize,
                height: canvas.height as usize,
                pixels: canvas.pixels.clone(),
            };
            fs::write(&path, freedkii_render::png_bytes(&frame)).unwrap();
        }
        let (cx, cy) = game.tile_centre(crypt.at.0, crypt.at.1);
        let pixel = |x: i32, y: i32| canvas.pixels[(y * LOGICAL_W + x) as usize];
        assert_eq!(
            pixel(cx, cy),
            [84, 84, 94, 255],
            "the crypt's cross is drawn on its tile"
        );
    }

    /// Every room's furniture is a shipped model that projects to the canvas.
    #[test]
    fn retail_room_furniture_loads_and_draws() {
        let Some(bytes) = find_wad("Meshes.WAD") else {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        };
        let wad = freedkii_wad::Wad::parse(&bytes).unwrap();
        let mut canvas = Canvas::new(240, 200);
        for room in RoomKind::ALL {
            match room_furniture(room) {
                Some((name, _)) => {
                    let art = StaticArt::load(&wad, name)
                        .unwrap_or_else(|| panic!("{name} ({room:?}) is not a static mesh"));
                    assert!(!art.triangles.is_empty(), "{name} has no triangles");
                    assert!(art.max[2] > art.min[2], "{name} has no height");
                    draw_static(&mut canvas, &art, 120, 120, [160, 150, 130, 255], 60.0);
                }
                None => assert!(
                    matches!(room, RoomKind::WoodenBridge | RoomKind::StoneBridge),
                    "{room:?} has no furniture"
                ),
            }
        }
        let covered = canvas.pixels.iter().filter(|p| **p != VOID).count();
        assert!(covered > 500, "furniture only covered {covered} pixels");
    }

    /// Every trap is drawn from the model `Meshes.WAD` ships for it.
    #[test]
    fn retail_trap_models_load_and_draw() {
        let Some(bytes) = find_wad("Meshes.WAD") else {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        };
        let wad = freedkii_wad::Wad::parse(&bytes).unwrap();
        let mut canvas = Canvas::new(240, 200);
        for kind in TrapKind::ALL {
            let name = trap_mesh_name(kind);
            let art = PropArt::load(&wad, name)
                .unwrap_or_else(|| panic!("{name} ({kind:?}) does not parse"));
            match &art {
                PropArt::Static(art) => {
                    assert!(!art.triangles.is_empty(), "{name} has no triangles");
                    assert!(art.max[2] > art.min[2], "{name} has no height");
                }
                PropArt::Animated(art) => {
                    assert!(art.anim.frames > 0, "{name} has no frames");
                    assert!(art.max[2] > art.min[2], "{name} has no height");
                }
            }
            art.draw_prop(&mut canvas, 120, 120, trap_colour(kind), 40.0);
        }
        let covered = canvas.pixels.iter().filter(|p| **p != VOID).count();
        assert!(covered > 500, "trap models only covered {covered} pixels");
    }

    /// The engine's own gold heap parses and projects to the canvas.
    #[test]
    fn retail_gold_pile_model_loads_and_draws() {
        let Some(bytes) = find_wad("Meshes.WAD") else {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        };
        let wad = freedkii_wad::Wad::parse(&bytes).unwrap();
        let pile = PropArt::load(&wad, "Gold Pile.kmf").expect("Gold Pile.kmf");
        let mut canvas = Canvas::new(240, 200);
        pile.draw_prop(&mut canvas, 120, 140, [214, 176, 64, 255], 24.0);
        let covered = canvas.pixels.iter().filter(|p| **p != VOID).count();
        assert!(covered > 20, "the pile only covered {covered} pixels");
    }

    /// The heart chamber's own arch and base disc parse and draw.
    #[test]
    fn retail_heart_chamber_models_load_and_draw() {
        let Some(bytes) = find_wad("Meshes.WAD") else {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        };
        let wad = freedkii_wad::Wad::parse(&bytes).unwrap();
        let mut canvas = Canvas::new(240, 200);
        for name in ["DHeart Arches.kmf", "DHeartPlug.kmf"] {
            let art = StaticArt::load(&wad, name).unwrap_or_else(|| panic!("{name}"));
            assert!(!art.triangles.is_empty(), "{name} has no triangles");
            assert!(art.max[2] > art.min[2], "{name} has no height");
            draw_static(&mut canvas, &art, 120, 150, [168, 138, 128, 255], 48.0);
        }
        let covered = canvas.pixels.iter().filter(|p| **p != VOID).count();
        assert!(covered > 300, "the heart chamber only covered {covered} pixels");
    }

    /// The engine's own wall torch parses and projects to the canvas.
    #[test]
    fn retail_torch_model_loads_and_draws() {
        let Some(bytes) = find_wad("Meshes.WAD") else {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        };
        let wad = freedkii_wad::Wad::parse(&bytes).unwrap();
        let torch = PropArt::load(&wad, "Torch1.kmf").expect("Torch1.kmf");
        let mut canvas = Canvas::new(240, 200);
        torch.draw_prop(&mut canvas, 120, 150, [206, 176, 132, 255], 30.0);
        let covered = canvas.pixels.iter().filter(|p| **p != VOID).count();
        assert!(covered > 20, "the torch only covered {covered} pixels");
    }

    /// The front end draws with the typefaces the game itself ships.
    #[test]
    fn the_frontend_uses_its_own_typeface() {
        if find_wad("Frontend.WAD").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let art = UiArt::load().expect("retail art");
        let font = art
            .font_label
            .as_ref()
            .expect("the front end's 20 point face");
        assert!(
            font.measure("NEW CAMPAIGN", 1) > 100,
            "proportional width must come from the font's own advances"
        );
        let glyph = font.glyph('N').expect("capital N");
        assert!(glyph.width > 0 && glyph.height > 0);
        assert!(
            glyph.alpha.iter().any(|alpha| *alpha > 200),
            "run-length rows must decode to solid coverage"
        );
    }

    /// Every main-menu label names the action that button actually performs.
    #[test]
    fn the_main_menu_labels_match_their_buttons() {
        let normal = Difficulty::Normal;
        assert_eq!(menu_label(0, false, false, normal), "NEW CAMPAIGN");
        assert_eq!(menu_label(1, false, false, normal), "LOAD GAME");
        assert_eq!(menu_label(2, false, false, normal), "LEVEL SELECT");
        assert_eq!(menu_label(3, false, false, normal), "CAMPAIGN MAP");
        assert_eq!(menu_label(4, false, false, normal), "SKIRMISH MAPS");
        assert_eq!(menu_label(5, false, false, normal), "SOUND: OFF");
        assert_eq!(menu_label(5, true, false, normal), "SOUND: ON");
        assert_eq!(menu_label(6, false, false, normal), "FILMS: OFF");
        assert_eq!(menu_label(6, false, true, normal), "FILMS: ON");
        assert_eq!(menu_label(7, false, false, normal), "DIFFICULTY: NORMAL");
        assert_eq!(menu_label(7, false, false, Difficulty::Hard), "DIFFICULTY: HARD");
        assert_eq!(menu_label(8, false, false, normal), "QUIT");
        // The nine buttons share the left column without overlapping.
        assert!(menu_button(8).y + menu_button(8).h <= LOGICAL_H);
        for index in 1..MENU_ITEMS.len() {
            assert!(menu_button(index - 1).y + menu_button(index - 1).h <= menu_button(index).y);
        }
    }

    /// The campaign map places all twenty realms from the front end's table.
    #[test]
    fn the_campaign_map_places_every_realm() {
        if find_wad("Frontend.WAD").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let options = GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: None,
            movies: false,
            menu: true,
        };
        let mut game = Game::new(&options);
        // The title picture is drawn first; a click opens the main menu.
        game.press(640, 360, Click::Left);
        let rect = menu_button(3);
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert!(game.menu_active());
        let markers = game
            .art
            .as_ref()
            .map(|art| art.markers.clone())
            .unwrap_or_default();
        assert_eq!(markers.len(), 20, "every realm needs a marker");
        let (_, _, rect) = markers.iter().find(|(level, _, _)| *level == 12).unwrap();
        let x = rect.x + rect.w / 2;
        let y = rect.y + rect.h / 2;
        game.press(x, y, Click::Left);
        assert!(!game.menu_active(), "the marker starts its realm");
        assert_eq!(game.world.level, 11, "marker 12 opens realm twelve");
        assert!(game.showing_briefing());
    }

    /// The front end opens the chosen realm, and the level list picks one.
    #[test]
    fn the_front_end_opens_a_realm() {
        let options = GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: None,
            movies: false,
            menu: true,
        };
        let mut game = Game::new(&options);
        assert!(game.menu_active());
        let tick = game.world.tick;
        game.update(0.5);
        assert_eq!(game.world.tick, tick, "no realm runs behind the menu");

        // The title picture is drawn first; a click opens the main menu.
        game.press(640, 360, Click::Left);
        let rect = menu_button(0);
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert!(!game.menu_active(), "New Campaign closes the menu");
        assert_eq!(game.world.level, 0);
        assert!(game.showing_briefing());

        let mut game = Game::new(&options);
        game.press(640, 360, Click::Left);
        let rect = menu_button(2);
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert!(game.menu_active(), "Level Select stays in the menu");
        let rect = menu_cell(4);
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert!(!game.menu_active());
        assert_eq!(game.world.level, 4, "the fifth cell opens realm five");
        assert!(game.showing_briefing());
    }

    /// The menu's difficulty button cycles the setting a new realm starts at.
    #[test]
    fn the_front_end_cycles_the_difficulty() {
        let options = GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: None,
            movies: false,
            menu: true,
        };
        let mut game = Game::new(&options);
        game.press(640, 360, Click::Left);
        let rect = menu_button(7);
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert_eq!(game.world.difficulty, Difficulty::Hard);
        assert!(game.menu_active(), "the setting stays in the menu");
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert_eq!(game.world.difficulty, Difficulty::Easy);
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert_eq!(game.world.difficulty, Difficulty::Normal);

        // A new campaign reads the setting the menu left behind.
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert_eq!(game.world.difficulty, Difficulty::Hard);
        let start = menu_button(0);
        game.press(start.x + 4, start.y + 4, Click::Left);
        assert_eq!(game.world.difficulty, Difficulty::Hard);
    }

    /// The front end's map page offers every shipped non-campaign map and
    /// opens the one that is clicked.
    #[test]
    fn the_front_end_opens_a_skirmish_map() {
        let Some(dir) = freedkii_level::autodetect() else {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        };
        let expected: Vec<String> = freedkii_level::map_names(&dir)
            .into_iter()
            .filter(|name| !name.to_ascii_lowercase().starts_with("level"))
            .collect();
        if expected.is_empty() {
            eprintln!("skipped: the install ships no non-campaign maps");
            return;
        }
        let options = GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: Some(dir),
            movies: false,
            menu: true,
        };
        let mut game = Game::new(&options);
        // The title picture may come first; a click opens the main menu.
        game.press(640, 360, Click::Left);
        let rect = menu_button(4);
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert!(game.menu_active(), "the map page stays in the menu");
        assert_eq!(
            game.menu.as_ref().map(|menu| menu.page),
            Some(MenuPage::Maps)
        );
        let names = game
            .menu
            .as_ref()
            .map(|menu| menu.maps.clone())
            .unwrap_or_default();
        assert_eq!(names, expected, "every non-campaign map is offered");
        // Every cell the page draws fits inside the window.
        let last = map_cell(names.len() - 1);
        assert!(last.y + last.h <= LOGICAL_H, "the last cell is on screen");

        let index = names
            .iter()
            .position(|name| name.eq_ignore_ascii_case("King Of The Hill"))
            .unwrap_or(0);
        let cell = map_cell(index);
        game.press(cell.x + 4, cell.y + 4, Click::Left);
        assert!(!game.menu_active(), "a map starts its own game");
        assert_eq!(game.world.map_name.as_deref(), Some(names[index].as_str()));
        assert!(game.world.is_skirmish());
        assert!(game.showing_briefing());
        assert!(game.original_map.is_some(), "the map is the retail one");
    }

    /// `--map` opens one shipped map as its own game, and RESTART rebuilds
    /// that map rather than falling back to a campaign realm.
    #[test]
    fn a_named_map_opens_as_its_own_game() {
        let Some(dir) = freedkii_level::autodetect() else {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        };
        // The first skirmish map the install ships that builds a world.
        let mut chosen = None;
        for name in freedkii_level::map_names(&dir) {
            if name.to_ascii_lowercase().starts_with("level") {
                continue;
            }
            let builds = freedkii_level::load_named(&dir, &name)
                .and_then(|loaded| loaded.to_map_world(3, Difficulty::Normal));
            if builds.is_ok() {
                chosen = Some(name);
                break;
            }
        }
        let Some(name) = chosen else {
            eprintln!("skipped: the install ships no playable skirmish map");
            return;
        };
        let options = GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: Some(name.clone()),
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: Some(dir),
            movies: false,
            menu: true,
        };
        let mut game = Game::new(&options);
        assert!(!game.menu_active(), "--map opens the map, not the menu");
        assert!(game.world.is_skirmish());
        assert_eq!(game.world.level_name(), name);
        assert!(game.showing_briefing());
        assert!(game
            .original_map
            .as_ref()
            .is_some_and(|path| path.exists()));

        // RESTART rebuilds the same named map, not realm one.
        game.world.gold = 123_456;
        game.restart();
        assert!(game.world.is_skirmish());
        assert_eq!(game.world.level_name(), name);
        assert_ne!(game.world.gold, 123_456, "restart resets the gold");

        // Even a won map has no next realm.
        game.world.outcome = Some(Outcome::Victory);
        game.next_level();
        assert!(game.world.is_skirmish(), "next level must not leave the map");
        let note = game
            .toast
            .as_ref()
            .map(|(text, _)| text.as_str())
            .unwrap_or("");
        assert!(note.contains("no next realm"), "{note}");
    }

    /// The shipped cutscene runs before the briefing, and any input skips it.
    #[test]
    fn a_cutscene_precedes_the_briefing() {
        if find_data("Movies/BullfrogIntro.tgq").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let options = GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: None,
            movies: true,
            menu: false,
        };
        let mut game = Game::new(&options);
        if !game.showing_movie() {
            eprintln!("skipped: ffmpeg/ffprobe are not installed");
            return;
        }
        let tick = game.world.tick;
        game.update(0.05);
        assert_eq!(game.world.tick, tick, "the level waits behind the film");
        assert!(game.showing_briefing(), "the briefing waits behind the film");
        game.press(10, 10, Click::Left);
        assert!(!game.showing_movie(), "a click skips to the briefing");
        assert!(game.showing_briefing());
    }

    /// The Hand of Evil sprites load, and the pointer paints them.
    #[test]
    fn the_hand_of_evil_is_drawn() {
        if find_wad("Sprite.WAD").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let options = GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: None,
            movies: false,
            menu: false,
        };
        let mut game = Game::new(&options);
        game.begin_level();
        let frame = game.draw();
        assert!(
            game.art.as_ref().and_then(|art| art.cursor_idle.as_ref()).is_some(),
            "Idle.png was not loaded"
        );
        game.pointer = Some((640, 400));
        let with_pointer = game.draw();
        let changed = frame
            .pixels
            .iter()
            .zip(with_pointer.pixels.iter())
            .filter(|(a, b)| a != b)
            .count();
        assert!(changed > 200, "the cursor covered only {changed} pixels");
    }

    /// A loose Portal Gem is drawn at its tile, and arming group-select puts
    /// its instruction in the top strip.
    #[test]
    fn portal_gems_and_group_select_are_visible() {
        if find_wad("Sprite.WAD").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let options = GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: None,
            movies: false,
            menu: false,
        };
        let mut game = Game::new(&options);
        game.begin_level();
        let (gx, gy) = (0..game.world.grid.height())
            .flat_map(|y| (0..game.world.grid.width()).map(move |x| (x, y)))
            .find(|(x, y)| {
                game.world
                    .grid
                    .get(*x, *y)
                    .is_some_and(|tile| tile.is_walkable())
                    && *x > 6
                    && *y > 6
                    && *x < game.world.grid.width() - 6
                    && *y < game.world.grid.height() - 6
            })
            .expect("a walkable tile inside the map");
        game.cam_x = gx as f64;
        game.cam_y = gy as f64;
        let plain = game.draw();
        game.world.portal_gems.push(freedkii_core::PortalGem {
            at: (gx, gy),
            owner: 1,
        });
        let with_gem = game.draw();
        assert!(
            plain
                .pixels
                .iter()
                .zip(with_gem.pixels.iter())
                .filter(|(a, b)| a != b)
                .count()
                > 20,
            "the Gem changed no pixels"
        );
        game.group_select = true;
        let group = game.draw();
        let strip_changed = (0..TOP_H as usize * LOGICAL_W as usize)
            .filter(|index| group.pixels[*index] != with_gem.pixels[*index])
            .count();
        assert!(
            strip_changed > 100,
            "group-select changed only {strip_changed} strip pixels"
        );
    }

    /// Every door the maps author is drawn from the model its own
    /// `Doors.kwd` row names; the two barricades name none and stay fences.
    #[test]
    fn retail_door_models_load_and_draw() {
        if find_wad("Meshes.WAD").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let art = UiArt::load().expect("UI art");
        assert_eq!(art.door_meshes.len(), DoorKind::ALL_ROWS.len());
        for kind in DoorKind::ALL_ROWS {
            match kind {
                DoorKind::Barricade | DoorKind::HeroBarricade => {
                    assert!(art.door_mesh(kind).is_none(), "{kind:?} is a fence");
                }
                _ => {
                    let mesh = art
                        .door_mesh(kind)
                        .unwrap_or_else(|| panic!("{kind:?} has no model"));
                    assert!(mesh.anim.frames > 1, "{kind:?} is a single pose");
                    assert!(mesh.max[2] - mesh.min[2] > 0.9, "{kind:?} has no height");
                }
            }
        }
        // The wooden row is `DoorA-Close`, a ten-frame closing cycle whose last
        // frame is the shut door the port draws.
        let wood = art.door_mesh(DoorKind::Wooden).unwrap();
        assert_eq!(wood.anim.frames, 10);
        let mut canvas = Canvas::new(240, 240);
        draw_mesh(
            &mut canvas,
            wood,
            120,
            150,
            door_colour(DoorKind::Wooden),
            60.0,
            9.0,
        );
        let covered = canvas.pixels.iter().filter(|pixel| **pixel != VOID).count();
        assert!(covered > 1_000, "the door covered only {covered} pixels");
    }

    /// The world's own tile art: the shipped portal arch and hero gate.
    #[test]
    fn the_world_tile_meshes_load() {
        if find_wad("Meshes.WAD").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let art = UiArt::load().expect("UI art");
        // `PORTAL0` is the portal's own arch (267 triangles); the higher
        // `PORTALn` files are small fragments, so the arch is what is drawn.
        let portal = art.portal.as_ref().expect("the portal mesh");
        assert!(portal.triangles.len() > 200, "the portal arch has geometry");
        assert!(
            portal.max[2] - portal.min[2] > 1.0,
            "the portal arch stands up"
        );
        let gate = art.hero_gate.as_ref().expect("the hero gate mesh");
        assert!(gate.triangles.len() > 10, "the gate has geometry");
    }

    /// The front end opens on the original's title picture, and any key
    /// hands over to the main menu over the hall.
    #[test]
    fn the_front_end_opens_on_the_shipped_title_screen() {
        if find_wad("Frontend.WAD").is_none() {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        }
        let options = GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: None,
            movies: false,
            menu: true,
        };
        let mut game = Game::new(&options);
        assert_eq!(
            game.menu.as_ref().map(|menu| menu.page),
            Some(MenuPage::Title)
        );
        let frame = game.draw();
        // The shipped picture is the fiery red one; a single flat fill of the
        // old placeholder would have no such pixel.
        assert!(
            frame
                .pixels
                .iter()
                .any(|pixel| pixel[0] > 120 && pixel[1] < 90),
            "the title picture was not drawn"
        );
        assert!(game.key("x"));
        assert_eq!(
            game.menu.as_ref().map(|menu| menu.page),
            Some(MenuPage::Main)
        );
    }

    /// The frontend must yield the logo and one framed picture per level code.
    #[test]
    fn frontend_art_loads() {
        let Some(bytes) = find_wad("Frontend.WAD") else {
            eprintln!("skipped: set FREEDKII_DATA to the DK2 data directory");
            return;
        };
        let wad = freedkii_wad::Wad::parse(&bytes).unwrap();
        let logo = wad.find("Logo.png").expect("Logo.png");
        let logo = Art::decode(wad.data(logo).unwrap()).expect("logo decodes");
        assert!(logo.width > 0 && logo.height > 0);

        // The title picture and both button frames are the front end's own.
        for name in ["TitleScreen\\Titlescreen.png", "Bigbutton.PNG", "BigBtonSel.PNG"] {
            let index = find_ci(&wad, name).unwrap_or_else(|| panic!("{name} is missing"));
            let art = Art::decode(wad.data(index).unwrap()).expect("art decodes");
            assert!(art.width > 0 && art.height > 0, "{name} is empty");
        }

        let vignettes = load_vignettes(&wad);
        for key in ["1", "12", "11a", "15b", "20"] {
            let (_, art) = vignettes
                .iter()
                .find(|(name, _)| name == key)
                .unwrap_or_else(|| panic!("no vignette for level {key}"));
            assert_eq!(art.width, 144, "level {key} picture width");
            assert_eq!(art.height, 112, "level {key} picture height");
        }
    }

    /// The HUD's SAVE and LOAD buttons open a six-slot window that pauses the
    /// realm, writes the chosen slot and reads it back.
    #[test]
    fn the_save_window_round_trips_a_slot() {
        let options = GuiOptions {
            seed: 5,
            level: 2,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: None,
            movies: false,
            menu: false,
        };
        let mut game = Game::new(&options);
        game.begin_level();
        let slot = SAVE_SLOTS - 1;
        let path = slot_file(slot);
        fs::remove_file(&path).ok();
        let gold = game.world.gold;

        let rect = save_rect();
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert!(game.slots_open(), "SAVE opens the window");
        assert!(game.paused, "the window pauses the realm");
        let row = slot_row(slot);
        game.press(row.x + 4, row.y + 4, Click::Left);
        assert!(!game.slots_open(), "a slot press closes the window");
        assert!(!game.paused, "closing resumes the realm");
        let summary = slot_summary(slot).expect("the slot file exists");
        assert!(summary.starts_with("REALM 3"), "{summary}");

        // Wreck the live world, then read the slot back through LOAD.
        game.world.gold = gold + 1;
        let rect = load_rect();
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert!(game.slots_open(), "LOAD opens the window");
        let row = slot_row(slot);
        game.press(row.x + 4, row.y + 4, Click::Left);
        assert!(!game.slots_open());
        assert_eq!(game.world.level, 2);
        assert_eq!(game.world.gold, gold, "the slot restores the saved gold");

        // An empty slot is refused and the window stays up.
        fs::remove_file(&path).ok();
        let rect = load_rect();
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        let row = slot_row(slot);
        game.press(row.x + 4, row.y + 4, Click::Left);
        assert!(game.slots_open(), "an empty slot keeps the window open");
        let note = game
            .slot_menu
            .as_ref()
            .and_then(|menu| menu.note.clone())
            .expect("the refusal is shown in the window");
        assert!(note.contains("empty"), "{note}");
        let cancel = slot_cancel();
        game.press(cancel.x + 4, cancel.y + 4, Click::Left);
        assert!(!game.slots_open(), "CANCEL closes the window");
    }

    /// LOAD GAME on the front end opens the same six slots and enters the
    /// realm a slot holds.
    #[test]
    fn the_front_end_loads_a_numbered_slot() {
        let options = GuiOptions {
            seed: 3,
            level: 0,
            part: 0,
            map: None,
            difficulty: Difficulty::Normal,
            sound: false,
            screenshot: None,
            maps: None,
            movies: false,
            menu: true,
        };
        let mut game = Game::new(&options);
        let saved = Game::new(&GuiOptions {
            menu: false,
            level: 4,
            ..options
        });
        let slot = 0;
        let path = slot_file(slot);
        fs::write(&path, saved.world.save_text()).unwrap();

        // The title picture is drawn first; a click opens the main menu.
        game.press(640, 360, Click::Left);
        let rect = menu_button(1);
        game.press(rect.x + 4, rect.y + 4, Click::Left);
        assert!(game.slots_open(), "LOAD GAME opens the window");
        assert!(game.menu_active(), "the front end stays behind it");
        let row = slot_row(slot);
        game.press(row.x + 4, row.y + 4, Click::Left);
        fs::remove_file(&path).ok();
        assert!(!game.slots_open());
        assert!(!game.menu_active(), "a load leaves the front end");
        assert_eq!(game.world.level, 4);
    }
}
