//! FreeDKII's graphical renderer.
//!
//! Everything here is ordinary safe Rust: a small RGBA framebuffer, procedural
//! tile and unit art, and a PNG writer (stored-deflate blocks plus CRCs). There
//! are no image crates, no GPU and no platform calls, so the same frames are
//! produced on every Unix.
#![forbid(unsafe_code)]

use freedkii_core::{
    CreatureKind, Door, Hero, RoomKind, Tile, Trap, World, MAP_HEIGHT, MAP_WIDTH,
};

/// Pixels per map tile.
pub const CELL: usize = 16;
/// Frame width in pixels.
pub const WIDTH: usize = MAP_WIDTH as usize * CELL;
/// Frame height in pixels.
pub const HEIGHT: usize = MAP_HEIGHT as usize * CELL;

/// A simple RGBA framebuffer.
#[derive(Clone, Debug)]
pub struct Framebuffer {
    /// Width in pixels.
    pub width: usize,
    /// Height in pixels.
    pub height: usize,
    /// Row-major RGBA pixels.
    pub pixels: Vec<[u8; 4]>,
}

impl Framebuffer {
    /// A black frame.
    pub fn new(width: usize, height: usize) -> Framebuffer {
        Framebuffer {
            width,
            height,
            pixels: vec![[0, 0, 0, 255]; width * height],
        }
    }

    fn put(&mut self, x: i32, y: i32, colour: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        self.pixels[y as usize * self.width + x as usize] = colour;
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, colour: [u8; 4]) {
        for py in y..y + h {
            for px in x..x + w {
                self.put(px, py, colour);
            }
        }
    }

    fn diamond(&mut self, cx: i32, cy: i32, radius: i32, colour: [u8; 4]) {
        for dy in -radius..=radius {
            let span = radius - dy.abs();
            for dx in -span..=span {
                self.put(cx + dx, cy + dy, colour);
            }
        }
    }

    fn outline_diamond(&mut self, cx: i32, cy: i32, radius: i32, colour: [u8; 4]) {
        for i in 0..=radius {
            self.put(cx - i, cy - (radius - i), colour);
            self.put(cx + i, cy - (radius - i), colour);
            self.put(cx - i, cy + (radius - i), colour);
            self.put(cx + i, cy + (radius - i), colour);
        }
    }

    fn triangle(&mut self, cx: i32, cy: i32, half: i32, colour: [u8; 4]) {
        for row in 0..half * 2 {
            let span = half - (row - half).abs();
            for dx in -span..=span {
                self.put(cx + dx, cy - half + row, colour);
            }
        }
    }
}

/// The colour of a room's floor.
pub fn room_colour(room: RoomKind) -> [u8; 4] {
    match room {
        RoomKind::Treasury => [126, 100, 42, 255],
        RoomKind::Lair => [96, 64, 52, 255],
        RoomKind::TrainingRoom => [92, 96, 108, 255],
        RoomKind::Hatchery => [70, 104, 52, 255],
        RoomKind::Library => [56, 76, 116, 255],
        RoomKind::GuardRoom => [122, 56, 52, 255],
        RoomKind::Workshop => [118, 82, 44, 255],
        RoomKind::Casino => [120, 56, 102, 255],
        RoomKind::Temple => [62, 112, 124, 255],
        RoomKind::Prison => [66, 66, 72, 255],
        RoomKind::CombatPit => [112, 44, 40, 255],
        RoomKind::Graveyard => [72, 86, 68, 255],
        RoomKind::TortureChamber => [86, 52, 92, 255],
        RoomKind::WoodenBridge => [120, 86, 52, 255],
        RoomKind::StoneBridge => [110, 110, 114, 255],
        RoomKind::DungeonHeart => [110, 44, 48, 255],
    }
}

/// The colour of a creature's marker.
pub fn creature_colour(kind: CreatureKind) -> [u8; 4] {
    match kind {
        CreatureKind::Imp => [176, 132, 92, 255],
        CreatureKind::Goblin => [110, 150, 70, 255],
        CreatureKind::Skeleton => [220, 220, 198, 255],
        CreatureKind::Warlock => [128, 92, 196, 255],
        CreatureKind::DarkElf => [96, 168, 200, 255],
        CreatureKind::Mistress => [204, 80, 148, 255],
        CreatureKind::Troll => [112, 128, 84, 255],
        CreatureKind::Salamander => [212, 108, 48, 255],
        CreatureKind::Vampire => [156, 40, 56, 255],
        CreatureKind::BileDemon => [132, 148, 60, 255],
        CreatureKind::BlackKnight => [70, 70, 86, 255],
        CreatureKind::DarkAngel => [88, 96, 148, 255],
        CreatureKind::Horny => [190, 40, 32, 255],
    }
}

fn noise(x: i32, y: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(3_747_613_931) ^ (y as u32).wrapping_mul(668_265_263);
    h ^= h >> 13;
    h = h.wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

fn shade(base: [u8; 4], delta: i32) -> [u8; 4] {
    let clamp = |value: i32| value.clamp(0, 255) as u8;
    [
        clamp(base[0] as i32 + delta),
        clamp(base[1] as i32 + delta),
        clamp(base[2] as i32 + delta),
        base[3],
    ]
}

/// Draw the whole dungeon.
pub fn render(world: &World) -> Framebuffer {
    let mut frame = Framebuffer::new(WIDTH, HEIGHT);

    // The frame is a fixed size, so a level larger than the original's 40x24
    // is cropped to its top-left corner rather than scaled.
    for ty in 0..world.grid.height().min(MAP_HEIGHT) {
        for tx in 0..world.grid.width().min(MAP_WIDTH) {
            let tile = world.grid.get(tx, ty).unwrap_or(Tile::Rock);
            draw_tile(&mut frame, tx, ty, tile);
        }
    }

    for pile in &world.gold_piles {
        let cx = pile.at.0 * CELL as i32 + 8;
        let cy = pile.at.1 * CELL as i32 + 8;
        frame.diamond(cx, cy + 1, 4, [92, 66, 24, 255]);
        frame.diamond(cx, cy, 3, [214, 176, 64, 255]);
        frame.put(cx, cy - 1, [246, 220, 120, 255]);
    }
    for loose in &world.crates {
        let cx = loose.at.0 * CELL as i32 + 8;
        let cy = loose.at.1 * CELL as i32 + 8;
        frame.diamond(cx, cy, 4, [188, 136, 72, 255]);
        frame.outline_diamond(cx, cy, 4, [96, 64, 32, 255]);
        frame.put(cx, cy, [96, 64, 32, 255]);
    }
    for trap in &world.traps {
        draw_trap(&mut frame, trap);
    }
    for boulder in &world.rolling_boulders {
        // The roll walks between tile centres; `step` is the fraction it has
        // taken toward the tile ahead, in 1/4096 of a tile.
        let t = (boulder.step as f64 / 4096.0).clamp(0.0, 1.0);
        let cx = (boulder.at.0 as f64 + boulder.dir.0 as f64 * t) as i32 * CELL as i32 + 8;
        let cy = (boulder.at.1 as f64 + boulder.dir.1 as f64 * t) as i32 * CELL as i32 + 8;
        frame.diamond(cx, cy, 5, [104, 100, 96, 255]);
        frame.outline_diamond(cx, cy, 6, [24, 22, 20, 255]);
        frame.put(cx - 1, cy - 1, [150, 146, 140, 255]);
    }
    for door in &world.doors {
        draw_door(&mut frame, door);
    }
    for creature in &world.creatures {
        let radius = if creature.kind == CreatureKind::Horny {
            6
        } else {
            4
        };
        // A rival Keeper's creature is tinted towards red, so the two armies
        // read apart at a glance.
        let mut colour = creature_colour(creature.kind);
        let rival = creature.is_rival(world.keeper_id());
        if rival {
            colour = [
                ((colour[0] as u16 + 200) / 2) as u8,
                ((colour[1] as u16 + 20) / 3) as u8,
                ((colour[2] as u16 + 20) / 3) as u8,
                255,
            ];
        }
        frame.diamond(
            creature.at.0 * CELL as i32 + 8,
            creature.at.1 * CELL as i32 + 8,
            radius,
            colour,
        );
        frame.outline_diamond(
            creature.at.0 * CELL as i32 + 8,
            creature.at.1 * CELL as i32 + 8,
            radius + 1,
            if rival {
                [230, 70, 60, 255]
            } else {
                [20, 20, 24, 255]
            },
        );
        hp_bar(
            &mut frame,
            creature.at,
            creature.hp,
            creature.max_hp(),
            [80, 220, 120, 255],
        );
    }
    for hero in &world.heroes {
        draw_hero(&mut frame, hero);
    }
    for prisoner in &world.prisoners {
        frame.rect(
            prisoner.at.0 * CELL as i32 + 6,
            prisoner.at.1 * CELL as i32 + 6,
            5,
            5,
            [180, 180, 190, 255],
        );
    }

    draw_heart(&mut frame, world.heart_at);
    frame
}

/// Base colour of a map tile, before texture.
pub fn tile_colour(tile: Tile) -> [u8; 4] {
    match tile {
        Tile::Rock => [38, 42, 54, 255],
        Tile::Dirt => [74, 56, 38, 255],
        Tile::Water => [26, 58, 96, 255],
        Tile::Lava => [150, 48, 20, 255],
        Tile::WoodenBridge => [104, 74, 44, 255],
        Tile::StoneBridge => [104, 104, 112, 255],
        Tile::Floor => [92, 78, 56, 255],
        Tile::Gold => [104, 78, 32, 255],
        Tile::Gems => [30, 66, 88, 255],
        Tile::Heart => [70, 22, 26, 255],
        Tile::HeroGate => [40, 26, 58, 255],
        Tile::Door => [78, 58, 40, 255],
        _ => tile.room().map(room_colour).unwrap_or([80, 80, 80, 255]),
    }
}

fn draw_tile(frame: &mut Framebuffer, tx: i32, ty: i32, tile: Tile) {
    let x = tx * CELL as i32;
    let y = ty * CELL as i32;
    let grain = (noise(tx, ty) % 13) as i32 - 6;
    let base = tile_colour(tile);
    frame.rect(x, y, CELL as i32, CELL as i32, shade(base, grain));

    if tile.room().is_some() {
        // A slightly lighter border on room tiles reads as tiled masonry.
        frame.rect(x, y, CELL as i32, 1, shade(base, 22));
        frame.rect(x, y, 1, CELL as i32, shade(base, 22));
        frame.rect(x, y + CELL as i32 - 1, CELL as i32, 1, shade(base, -16));
    }

    match tile {
        Tile::Gold | Tile::Gems => {
            let nugget = if tile == Tile::Gold {
                [240, 205, 72, 255]
            } else {
                [90, 225, 235, 255]
            };
            for i in 0..4 {
                let n = noise(tx * 7 + i, ty * 11 - i);
                let px = x + 2 + (n % 12) as i32;
                let py = y + 2 + ((n >> 8) % 12) as i32;
                frame.rect(px, py, 2, 2, nugget);
            }
        }
        Tile::Dirt | Tile::Floor => {
            if noise(tx, ty * 3) % 8 == 0 {
                frame.rect(x + 5, y + 9, 3, 2, shade(base, -18));
            }
        }
        Tile::Water => {
            let wave = noise(tx * 5, ty);
            frame.rect(x + 2 + (wave % 8) as i32, y + 5, 5, 1, [70, 130, 190, 255]);
            frame.rect(x + 3 + ((wave >> 8) % 7) as i32, y + 10, 4, 1, [48, 104, 160, 255]);
        }
        Tile::Lava => {
            let glow = noise(tx, ty * 7);
            frame.rect(x + 3 + (glow % 8) as i32, y + 4, 3, 2, [248, 150, 48, 255]);
            frame.rect(x + 2 + ((glow >> 8) % 8) as i32, y + 9, 2, 2, [232, 96, 32, 255]);
        }
        Tile::WoodenBridge | Tile::StoneBridge => {
            for i in 0..4 {
                frame.rect(x + 2 + i * 3, y + 3, 2, 10, shade(base, if i % 2 == 0 { 12 } else { -12 }));
            }
        }
        Tile::HeroGate => {
            frame.rect(x + 3, y + 2, 10, 12, [24, 14, 36, 255]);
            for i in 0..3 {
                frame.rect(x + 4 + i * 3, y + 3, 1, 10, [150, 90, 220, 255]);
            }
        }
        _ => {}
    }
}

fn draw_heart(frame: &mut Framebuffer, at: (i32, i32)) {
    let cx = at.0 * CELL as i32 + 8;
    let cy = at.1 * CELL as i32 + 8;
    frame.diamond(cx, cy, 7, [220, 46, 52, 255]);
    frame.outline_diamond(cx, cy, 8, [255, 210, 200, 255]);
    frame.rect(cx - 1, cy - 4, 2, 8, [255, 120, 120, 255]);
    frame.rect(cx - 4, cy - 1, 8, 2, [255, 120, 120, 255]);
}

fn draw_hero(frame: &mut Framebuffer, hero: &Hero) {
    let cx = hero.at.0 * CELL as i32 + 8;
    let cy = hero.at.1 * CELL as i32 + 8;
    let colour = if hero.enraged > 0 {
        [255, 210, 90, 255]
    } else if hero.kind == freedkii_core::HeroKind::Chicken {
        [250, 250, 250, 255]
    } else {
        [236, 236, 246, 255]
    };
    frame.triangle(cx, cy, 3, colour);
    frame.outline_diamond(cx, cy, 5, [130, 30, 40, 255]);
}

fn draw_trap(frame: &mut Framebuffer, trap: &Trap) {
    let x = trap.at.0 * CELL as i32;
    let y = trap.at.1 * CELL as i32;
    for i in 0..3 {
        frame.triangle(x + 4 + i * 4, y + 11, 2, [210, 70, 60, 255]);
    }
}

fn draw_door(frame: &mut Framebuffer, door: &Door) {
    let x = door.at.0 * CELL as i32;
    let y = door.at.1 * CELL as i32;
    frame.rect(x + 2, y, 12, CELL as i32, [120, 88, 52, 255]);
    for i in 0..3 {
        frame.rect(x + 4 + i * 4, y, 1, CELL as i32, [72, 50, 30, 255]);
    }
}

fn hp_bar(frame: &mut Framebuffer, at: (i32, i32), hp: i32, max: i32, colour: [u8; 4]) {
    if max <= 0 || hp >= max {
        return;
    }
    let width = 12i32;
    let filled = ((hp.max(0) as i64 * width as i64) / max.max(1) as i64) as i32;
    let x = at.0 * CELL as i32 + 2;
    let y = at.1 * CELL as i32 + 2;
    frame.rect(x, y, width, 2, [30, 30, 30, 255]);
    frame.rect(x, y, filled, 2, colour);
}

/// Encode a frame as a PNG file (8-bit RGBA, no external libraries).
pub fn png_bytes(frame: &Framebuffer) -> Vec<u8> {
    let mut raw = Vec::with_capacity(frame.height * (1 + frame.width * 4));
    for row in 0..frame.height {
        raw.push(0); // filter: none
        for column in 0..frame.width {
            raw.extend_from_slice(&frame.pixels[row * frame.width + column]);
        }
    }

    let mut out = Vec::new();
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(frame.width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(frame.height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &zlib_stored(&raw));
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Render the world straight to PNG bytes.
pub fn render_png(world: &World) -> Vec<u8> {
    png_bytes(&render(world))
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + byte as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

/// A zlib stream using uncompressed (stored) deflate blocks.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 65_535 * 5 + 16);
    out.extend_from_slice(&[0x78, 0x01]);
    let mut offset = 0;
    if data.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    }
    while offset < data.len() {
        let take = (data.len() - offset).min(65_535);
        let last = offset + take == data.len();
        out.push(if last { 1 } else { 0 });
        out.extend_from_slice(&(take as u16).to_le_bytes());
        out.extend_from_slice(&(!(take as u16)).to_le_bytes());
        out.extend_from_slice(&data[offset..offset + take]);
        offset += take;
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use freedkii_core::RollingBoulder;

    #[test]
    fn png_has_signature_and_expected_size() {
        let world = World::start(23, 0);
        let png = render_png(&world);
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(&png[12..16], b"IHDR");
        let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
        let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
        assert_eq!(width as usize, WIDTH);
        assert_eq!(height as usize, HEIGHT);
        assert!(png.windows(4).any(|w| w == b"IEND"));
        assert!(png.len() > 100_000);
    }

    #[test]
    fn frame_contains_many_colours() {
        let world = World::start(23, 2);
        let frame = render(&world);
        let mut colours = Vec::new();
        for pixel in &frame.pixels {
            if !colours.contains(pixel) {
                colours.push(*pixel);
            }
        }
        assert!(colours.len() > 40, "only {} colours", colours.len());
    }

    #[test]
    fn every_tile_is_drawn() {
        let world = World::start(4, 1);
        let frame = render(&world);
        assert_eq!(frame.pixels.len(), WIDTH * HEIGHT);
        let unique = frame
            .pixels
            .iter()
            .filter(|p| **p != [0, 0, 0, 255])
            .count();
        assert_eq!(unique, WIDTH * HEIGHT);
    }

    #[test]
    fn a_rolling_boulder_is_drawn_on_its_own_tile() {
        let mut world = World::start(23, 0);
        world.grid.set(5, 5, Tile::Floor);
        world.rolling_boulders.push(RollingBoulder {
            at: (5, 5),
            id: 0,
            dir: (1, 0),
            step: 0,
            health: 4000,
            wear: 0,
            owner: 1,
        });
        let frame = render(&world);
        let cx = 5 * CELL as i32 + 8;
        let cy = 5 * CELL as i32 + 8;
        let pixel = frame.pixels[cy as usize * WIDTH + cx as usize];
        assert_eq!(pixel, [104, 100, 96, 255], "the stone body");
        let glint = frame.pixels[(cy as usize - 1) * WIDTH + cx as usize - 1];
        assert_eq!(glint, [150, 146, 140, 255], "the highlight");
    }
}
