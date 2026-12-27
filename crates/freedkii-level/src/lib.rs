//! Reader for Dungeon Keeper II's `.kld` level maps.
//!
//! `Data/editor/maps` holds the campaign in pairs: `<Name>Map.kld` is the
//! terrain, and `<Name>Things.kld`, `<Name>Players.kld`,
//! `<Name>Triggers.kld` and `<Name>Variables.kld` describe what stands on it.
//! The terrain layer rebuilds the dungeon; the `Things` and `Players` layers
//! rebuild who is standing in it and with how much gold (see [`data`]). The
//! `Variables` tables supply the original economy, and `Triggers` is decoded
//! into the authored condition/action tree (see [`triggers`]); the engine uses
//! the variables and is growing an interpreter for the scripts.
//!
//! `Data/Text/Default` holds the level's strings and speech subtitles in
//! `BFST` tables, so objectives, information lines and spoken subtitles come
//! out as the shipped English rather than placeholder ids (see [`text`]).
//!
//! Format, recovered from the shipped files and checked on all 56 maps:
//!
//! ```text
//! 0x00  u32  record id            100
//! 0x04  u32  version              4
//! 0x08  u32  file size            equals the byte length
//! 0x0C  u32  record id + 1        101
//! 0x10  u32  extra header size    8   (the two dimension words)
//! 0x14  u32  width in tiles
//! 0x18  u32  height in tiles
//! 0x1C  u32  width * height * 4
//! 0x20  u32  payload size         equals the byte length minus 0x24
//! 0x24       width * height tiles, 4 bytes each
//! ```
//!
//! Every one of the 56 maps satisfies `0x24 + width * height * 4 == len`, and
//! the `0x10` word is `8` in all of them, so the dimensions are where the
//! header says they are rather than inferred.
//!
//! Each tile is four single bytes:
//!
//! ```text
//! +0  terrain   Terrain.kwd record index + 1
//! +1  flags     ownership / claim state, 1..6 in the shipped maps
//! +2  value     usually 1
//! +3  variant   always 1 in the shipped maps
//! ```
//!
//! The `+1` is proven by the border: every map's border is terrain `30`, and
//! it is exactly the perimeter (2*(w+h)-4 tiles) in every case, which is
//! `Terrain.kwd` record 29, *Edge of Map*. The empty fill is terrain `1` —
//! record 0, *Impenetrable Rock* — and the tile the heart stands on is `14`,
//! record 13, *Dungeon Heart*. Reading the byte as a direct index would make
//! the border a mana vault and the fill plain rock, which contradicts both
//! the perimeter arithmetic and the 5x5 heart block.
//!
//! Levels are named by number, with a letter for the multi-part missions the
//! original splits across maps (`Level6a`, `Level11A`, `Level15a`, ...).
//! [`find`] resolves a campaign number to its first part, case-insensitively,
//! because the shipped files mix `level2` and `Level13`.

#![forbid(unsafe_code)]

pub mod data;
pub mod text;
pub mod triggers;
pub mod variables;

pub use data::{
    creature_name, hero_kind, is_lord, keeper_creature, CreatureThing, DataError,
    GoodCreatureThing, ObjectThing, Player, PlayersFile, RoomThing, Thing, ThingsFile,
    CREATURE_NAMES, PLAYERS, THINGS,
};
pub use text::{GlyphMap, StringsFile, TextError};
pub use triggers::{
    ActionType, TriggerNode, TriggerTarget, TriggersError, TriggersFile, ACTION_NAMES, TARGET_NAMES,
};
pub use variables::{VariablesError, VariablesFile};

use freedkii_core::{
    Crate, CrateKind, CreatureKind, Difficulty, DoorKind, GoldPile, Grid, PlacedCreature,
    PlacedDoor, PlacedHero, PlacedKeeper, PlacedSpecial, PlacedSpellbook, PlacedTrap,
    PortalGem,
    ResearchStep as WorldResearchStep,
    ResearchTarget, RoomKind, SacrificeItem, SacrificeRecipe, Scenario, Spell, Tile, TrapKind, World,
    HEART_INCREASE_GOLD_SLOTS, MANA_MAX, PAYDAY_INTERVAL, SPECIAL_GOLD, TICKS_PER_SECOND,
};
use std::fmt;
use std::path::{Path, PathBuf};

/// Bytes before the first tile.
pub const HEADER_SIZE: usize = 0x24;
/// Bytes per tile.
pub const TILE_SIZE: usize = 4;
/// Largest map edge accepted, in tiles.
pub const MAX_EDGE: u32 = 512;

/// The 38 terrain records of `Terrain.kwd`, in record order.
///
/// Taken from the shipped table; `Terrain.kwd` record `i` is
/// `TERRAIN_NAMES[i]`, and a `.kld` tile stores `i + 1`.
pub const TERRAIN_NAMES: [&str; 38] = [
    "Impenetrable Rock",
    "Rock",
    "Dirt Path",
    "Water",
    "Lava",
    "Gold",
    "Gems",
    "Claimed Path",
    "Reinforced Wall",
    "Treasury",
    "Lair",
    "Portal",
    "Hatchery",
    "Dungeon Heart",
    "Library",
    "Training Room",
    "Wooden Bridge",
    "Guard Room",
    "Work Shop",
    "Prison",
    "Torture Chamber",
    "Temple",
    "Graveyard",
    "Casino",
    "Combat Pit",
    "Stone Bridge",
    "Fog Of War",
    "Hero Gate",
    "Hero Gate [ Tile ]",
    "Edge of Map",
    "Mana Vault",
    "Claimed Vault",
    "Hero Gate [ 2x2 ]",
    "Hero Gate [ FrontEnd ]",
    "Hero Lair",
    "Hero Stone Bridge",
    "Hero Gate [ 3x1 ]",
    "Claim Scan",
];

/// The `+0x190` flag word of each `Terrain.kwd` record, in record order.
///
/// Read from the shipped table beside [`TERRAIN_NAMES`]; the loader does not
/// use it, so it stays here for the engine's own bit groups: every room word
/// ends in `0x34`, the Portal and the hero gates use `0x20000034`/`0x20000014`
/// instead, and Impenetrable Rock and Edge of Map share all but bit 28.
/// `docs/reversing-dkii-exe.md` records which bits the engine tests.
pub const TERRAIN_FLAGS: [u32; 38] = [
    0x1105_0043, // Impenetrable Rock
    0x0084_0009, // Rock
    0x1000_8000, // Dirt Path
    0x1110_1082, // Water
    0x1108_1102, // Lava
    0x1184_0009, // Gold
    0x1100_000b, // Gems
    0x1000_a424, // Claimed Path
    0x1003_286d, // Reinforced Wall
    0x3000_0034, // Treasury
    0x3000_0034, // Lair
    0x2000_0034, // Portal
    0x3000_0034, // Hatchery
    0x3000_0034, // Dungeon Heart
    0x1000_0034, // Library
    0x1000_0034, // Training Room
    0x3000_0034, // Wooden Bridge
    0x3000_0034, // Guard Room
    0x3000_0034, // Work Shop
    0x1000_0034, // Prison
    0x3000_0034, // Torture Chamber
    0x3000_0034, // Temple
    0x3000_0034, // Graveyard
    0x3000_0034, // Casino
    0x3000_0034, // Combat Pit
    0x3000_0034, // Stone Bridge
    0x0000_000b, // Fog Of War
    0x2000_0014, // Hero Gate
    0x2000_0014, // Hero Gate [ Tile ]
    0x0105_0043, // Edge of Map
    0x1000_8000, // Mana Vault
    0x1000_8024, // Claimed Vault
    0x0080_0014, // Hero Gate [ 2x2 ]
    0x0000_0034, // Hero Gate [ FrontEnd ]
    0x0000_a404, // Hero Lair
    0x0000_0034, // Hero Stone Bridge
    0x0000_0014, // Hero Gate [ 3x1 ]
    0x1000_000b, // Claim Scan
];

/// One `.kld` terrain tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelTile {
    /// Terrain code; `terrain_name` decodes it.
    pub terrain: u8,
    /// Ownership / claim flags.
    pub flags: u8,
    /// Value byte; 1 in nearly every shipped tile.
    pub value: u8,
    /// Variant byte; 1 in every shipped tile.
    pub variant: u8,
}

impl LevelTile {
    /// The `Terrain.kwd` record name for this tile's terrain code.
    pub fn terrain_name(self) -> Option<&'static str> {
        terrain_name(self.terrain)
    }
}

/// The game tile a `.kld` terrain code becomes.
///
/// The mapping lives in the core so the loader and the trigger interpreter's
/// `Alter Terrain` action agree; it stays re-exported here because this is
/// where callers expect the level format.
pub use freedkii_core::tile_for;

/// Terrain code to `Terrain.kwd` name.
pub fn terrain_name(terrain: u8) -> Option<&'static str> {
    terrain
        .checked_sub(1)
        .and_then(|index| TERRAIN_NAMES.get(index as usize))
        .copied()
}

/// Why a `.kld` map could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KldError {
    /// The file is too small to hold a header.
    TooShort,
    /// The record id at `0x00` is not 100.
    BadId(u32),
    /// The version at `0x04` is not 4.
    BadVersion(u32),
    /// The size stored at `0x08` does not match the file length.
    LengthMismatch {
        /// Declared size.
        declared: u32,
        /// Actual length.
        actual: usize,
    },
    /// A dimension is zero or larger than [`MAX_EDGE`].
    BadDimensions {
        /// Declared width.
        width: u32,
        /// Declared height.
        height: u32,
    },
    /// The tile payload is not `width * height * 4` bytes.
    PayloadMismatch {
        /// Expected payload length.
        expected: usize,
        /// Actual payload length.
        actual: usize,
    },
}

impl fmt::Display for KldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KldError::TooShort => write!(f, "too short to be a .kld map"),
            KldError::BadId(id) => write!(f, "not a .kld map (id {id}, expected 100)"),
            KldError::BadVersion(version) => {
                write!(f, "unsupported .kld version {version} (expected 4)")
            }
            KldError::LengthMismatch { declared, actual } => write!(
                f,
                "header declares {declared} bytes but the file is {actual}"
            ),
            KldError::BadDimensions { width, height } => {
                write!(f, "implausible map size {width}x{height}")
            }
            KldError::PayloadMismatch { expected, actual } => {
                write!(f, "map payload is {actual} bytes, expected {expected}")
            }
        }
    }
}

/// A decoded `.kld` terrain layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelMap {
    width: u32,
    height: u32,
    tiles: Vec<LevelTile>,
}

impl LevelMap {
    /// Parse a `.kld` terrain map.
    pub fn parse(bytes: &[u8]) -> Result<LevelMap, KldError> {
        if bytes.len() < HEADER_SIZE {
            return Err(KldError::TooShort);
        }
        let id = u32_at(bytes, 0x00);
        if id != 100 {
            return Err(KldError::BadId(id));
        }
        let version = u32_at(bytes, 0x04);
        if version != 4 {
            return Err(KldError::BadVersion(version));
        }
        let declared = u32_at(bytes, 0x08);
        if declared as usize != bytes.len() {
            return Err(KldError::LengthMismatch {
                declared,
                actual: bytes.len(),
            });
        }
        let width = u32_at(bytes, 0x14);
        let height = u32_at(bytes, 0x18);
        if width == 0 || height == 0 || width > MAX_EDGE || height > MAX_EDGE {
            return Err(KldError::BadDimensions { width, height });
        }
        let declared_payload = u32_at(bytes, 0x20) as usize;
        let actual_payload = bytes.len() - HEADER_SIZE;
        if actual_payload != declared_payload {
            return Err(KldError::PayloadMismatch {
                expected: declared_payload,
                actual: actual_payload,
            });
        }
        let expected = width as usize * height as usize * TILE_SIZE;
        if actual_payload != expected {
            return Err(KldError::PayloadMismatch {
                expected,
                actual: actual_payload,
            });
        }

        let mut tiles = Vec::with_capacity(width as usize * height as usize);
        for chunk in bytes[HEADER_SIZE..].chunks_exact(TILE_SIZE) {
            tiles.push(LevelTile {
                terrain: chunk[0],
                flags: chunk[1],
                value: chunk[2],
                variant: chunk[3],
            });
        }
        Ok(LevelMap {
            width,
            height,
            tiles,
        })
    }

    /// Width in tiles.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in tiles.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Every tile, row-major.
    pub fn tiles(&self) -> &[LevelTile] {
        &self.tiles
    }

    /// The tile at a coordinate.
    pub fn get(&self, x: i32, y: i32) -> Option<LevelTile> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        Some(self.tiles[y as usize * self.width as usize + x as usize])
    }

    /// How many tiles use each terrain code, indexed by code.
    pub fn terrain_counts(&self) -> [u32; 256] {
        let mut counts = [0u32; 256];
        for tile in &self.tiles {
            counts[tile.terrain as usize] += 1;
        }
        counts
    }

    /// The terrain codes present, ascending.
    pub fn terrain_used(&self) -> Vec<u8> {
        let counts = self.terrain_counts();
        (0..=255u8)
            .filter(|code| counts[*code as usize] > 0)
            .collect()
    }

    /// The dungeon heart's tile, or `None` when the map has no heart tile.
    ///
    /// The heart is a 5x5 block of `Dungeon Heart` terrain. Some maps also
    /// paint narrow heart corridors, so the heart tile with the fullest 5x5
    /// neighbourhood wins; the count of reinforced wall around it breaks a
    /// tie, because the chamber is always ringed with reinforced wall.
    pub fn heart(&self) -> Option<(i32, i32)> {
        let heart = tile_for(14);
        let is_heart =
            |x: i32, y: i32| self.get(x, y).map(|tile| tile_for(tile.terrain)) == Some(heart);
        let mut best: Option<(u32, u32, (i32, i32))> = None;
        for y in 0..self.height as i32 {
            for x in 0..self.width as i32 {
                if !is_heart(x, y) {
                    continue;
                }
                let mut block = 0u32;
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        if is_heart(x + dx, y + dy) {
                            block += 1;
                        }
                    }
                }
                let mut wall = 0u32;
                for dy in -3..=3 {
                    for dx in -3..=3 {
                        if self.get(x + dx, y + dy).map(|tile| tile.terrain) == Some(9) {
                            wall += 1;
                        }
                    }
                }
                let candidate = (block, wall, (x, y));
                if best
                    .map(|(block, wall, _)| (candidate.0, candidate.1) > (block, wall))
                    .unwrap_or(true)
                {
                    best = Some(candidate);
                }
            }
        }
        best.map(|(_, _, at)| at)
    }

    /// Centre of the hero gate, or `None` when the map has no gate tile.
    pub fn gate(&self) -> Option<(i32, i32)> {
        self.centroid_of(Tile::HeroGate)
    }

    fn centroid_of(&self, want: Tile) -> Option<(i32, i32)> {
        let (mut sx, mut sy, mut n) = (0i64, 0i64, 0i64);
        for y in 0..self.height as i32 {
            for x in 0..self.width as i32 {
                let tile = self.get(x, y)?;
                if tile_for(tile.terrain) == want {
                    sx += x as i64;
                    sy += y as i64;
                    n += 1;
                }
            }
        }
        if n == 0 {
            None
        } else {
            Some(((sx / n) as i32, (sy / n) as i32))
        }
    }

    /// The cheapest corridor of rock tiles that joins two points.
    ///
    /// The original's levels assume imps dig the route to the hero gate;
    /// FreeDKII's heroes cannot dig, so a map whose gate is sealed would be
    /// unwinnable. This returns the fewest rock tiles that would have to
    /// become dirt to connect the two, and is empty when they already are.
    pub fn corridor(&self, from: (i32, i32), to: (i32, i32)) -> Vec<(i32, i32)> {
        let (w, h) = (self.width as i32, self.height as i32);
        if from.0 < 0 || from.1 < 0 || to.0 < 0 || to.1 < 0 || from.0 >= w || to.0 >= w {
            return Vec::new();
        }
        let cells = (w * h) as usize;
        let index = |x: i32, y: i32| (y * w + x) as usize;
        let mut cost = vec![u32::MAX; cells];
        let mut previous = vec![usize::MAX; cells];
        let mut heap = std::collections::BinaryHeap::new();
        let start = index(from.0, from.1);
        cost[start] = 0;
        heap.push(std::cmp::Reverse((0u32, start)));
        while let Some(std::cmp::Reverse((price, at))) = heap.pop() {
            if price > cost[at] {
                continue;
            }
            if at == index(to.0, to.1) {
                break;
            }
            let (x, y) = ((at as i32) % w, (at as i32) / w);
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w || ny >= h {
                    continue;
                }
                let Some(tile) = self.get(nx, ny) else {
                    continue;
                };
                // Walking open ground is free; each rock tile dug is one step
                // of work. Lava is avoided by pricing it as rock.
                let step = u32::from(!tile_for(tile.terrain).is_walkable());
                let next = index(nx, ny);
                if price + step < cost[next] {
                    cost[next] = price + step;
                    previous[next] = at;
                    heap.push(std::cmp::Reverse((price + step, next)));
                }
            }
        }
        let goal = index(to.0, to.1);
        if cost[goal] == u32::MAX {
            return Vec::new();
        }
        let mut path = Vec::new();
        let mut at = goal;
        while at != start {
            let (x, y) = ((at as i32) % w, (at as i32) / w);
            if cost[at] > 0 {
                path.push((x, y));
            }
            at = previous[at];
            if at == usize::MAX {
                return Vec::new();
            }
        }
        path.reverse();
        path
    }

    /// Convert the terrain layer into the core's grid, with the owner each
    /// tile records.
    pub fn to_grid(&self) -> Grid {
        let tiles: Vec<Tile> = self
            .tiles
            .iter()
            .map(|tile| tile_for(tile.terrain))
            .collect();
        let mut grid = Grid::new(self.width as i32, self.height as i32, tiles)
            .expect("LevelMap always holds exactly width * height tiles");
        for (index, tile) in self.tiles.iter().enumerate() {
            let x = (index % self.width as usize) as i32;
            let y = (index / self.width as usize) as i32;
            // Keep the authored variant: Reinforced Wall 9 and the bridges
            // 17/26 all share a tile type but not a terrain code.
            grid.set_terrain_code(x, y, tile.terrain);
            let owner = slab_owner(*tile);
            if owner != 0 {
                grid.set_owner(x, y, owner);
            }
        }
        grid
    }

    /// A one-line summary: size, heart, gate and how many portals and seams
    /// the level ships with.
    pub fn summary(&self) -> String {
        let counts = self.terrain_counts();
        let seams = counts[6] + counts[7];
        format!(
            "{}x{}  heart {}  gate {}  portals {}  gold/gems {}  rooms {}",
            self.width,
            self.height,
            self.heart()
                .map(|(x, y)| format!("{x},{y}"))
                .unwrap_or_else(|| "none".to_string()),
            self.gate()
                .map(|(x, y)| format!("{x},{y}"))
                .unwrap_or_else(|| "none".to_string()),
            counts[12],
            seams,
            counts[10]
                + counts[11]
                + counts[13]
                + counts[15]
                + counts[16]
                + counts[18]
                + counts[19]
                + counts[20]
                + counts[21]
                + counts[22]
                + counts[23]
                + counts[24]
                + counts[25],
        )
    }

    /// Build a playable world from this terrain.
    ///
    /// The heart is the centre of the heart tiles. The gate is the centre of
    /// the gate tiles; maps that ship no gate get one at the walkable tile
    /// farthest from the heart, which is where the original's heroes come in.
    pub fn to_world(&self, level: u32, seed: u64, difficulty: Difficulty) -> Result<World, String> {
        let (grid, heart, gate) = self.layout()?;
        Ok(World::from_layout(
            level, seed, difficulty, grid, heart, gate,
        ))
    }

    /// The playable layout: the grid with a route to the gate opened, the
    /// heart, and the gate.
    pub(crate) fn layout(&self) -> Result<(Grid, (i32, i32), (i32, i32)), String> {
        let mut grid = self.to_grid();
        let heart = self
            .heart()
            .ok_or_else(|| "the level has no dungeon heart tile".to_string())?;
        let gate = match self.gate() {
            Some(gate) => gate,
            None => {
                let gate = farthest_walkable(&grid, heart)
                    .ok_or_else(|| "the level has no walkable tile".to_string())?;
                grid.set(gate.0, gate.1, Tile::HeroGate);
                grid.set_owner(gate.0, gate.1, freedkii_core::GOOD_PLAYER);
                gate
            }
        };
        // The original expects imps to dig the route to the hero gate; heroes
        // in FreeDKII cannot dig or build bridges, so a gate sealed by rock,
        // water or lava would leave its waves stranded. Open the cheapest
        // corridor instead; only the tiles on it change, so the rest of a sea
        // or lava river keeps blocking.
        for (x, y) in self.corridor(gate, heart) {
            if matches!(
                grid.get(x, y),
                Some(Tile::Rock | Tile::Water | Tile::Lava)
            ) {
                grid.set(x, y, Tile::Dirt);
            }
        }
        if grid.get(gate.0, gate.1) != Some(Tile::HeroGate) {
            grid.set(gate.0, gate.1, Tile::HeroGate);
        }
        if grid.owner(gate.0, gate.1) == 0 {
            grid.set_owner(gate.0, gate.1, freedkii_core::GOOD_PLAYER);
        }
        Ok((grid, heart, gate))
    }
}

/// The door whose 1-based `Doors.kwd` record is `index`, if the core models
/// that row. All eight shipped rows are modelled, including the two the maps
/// author for the heroes.
fn door_kind(index: u8) -> Option<DoorKind> {
    DoorKind::ALL_ROWS
        .iter()
        .copied()
        .find(|kind| kind.kwd_index() == index)
}

/// What an `Objects.kwd` crate row holds, keyed by the id `Things.kld`
/// stores. The record names it: `Crate Spike` is a spike trap and `Crate
/// Wooden Door` a wooden door, so the row alone says what an imp hauls in.
/// Every other object row returns `None`.
fn crate_contents(object_id: u8) -> Option<CrateKind> {
    Some(match object_id {
        5 => CrateKind::Trap(TrapKind::Alarm),
        36 => CrateKind::Trap(TrapKind::Boulder),
        37 => CrateKind::Trap(TrapKind::Fear),
        38 => CrateKind::Trap(TrapKind::Fireburst),
        39 => CrateKind::Trap(TrapKind::Freeze),
        40 => CrateKind::Trap(TrapKind::Gas),
        41 => CrateKind::Trap(TrapKind::Lightning),
        42 => CrateKind::Trap(TrapKind::Sentry),
        43 => CrateKind::Trap(TrapKind::Spike),
        44 => CrateKind::Trap(TrapKind::Trigger),
        52 => CrateKind::Door(DoorKind::Wooden),
        53 => CrateKind::Door(DoorKind::Steel),
        54 => CrateKind::Door(DoorKind::Braced),
        55 => CrateKind::Door(DoorKind::Magic),
        56 => CrateKind::Door(DoorKind::Barricade),
        57 => CrateKind::Door(DoorKind::Secret),
        _ => return None,
    })
}

/// The trap whose 1-based `Traps.kwd` record is `index`, if the core models
/// that row. Gas, boulder, sentry, alarm, fireburst, lightning, spike, freeze,
/// fear, trigger and the guard post (11) are modelled, so every authored trap
/// row the maps use is staged. The good side's own sentry (14) and alarm (15)
/// are the same devices under another owner, so they stage as the modelled
/// kinds and fire at the Keeper.
fn trap_kind(index: u8) -> Option<TrapKind> {
    match index {
        14 => return Some(TrapKind::Sentry),
        15 => return Some(TrapKind::Alarm),
        _ => {}
    }
    TrapKind::ALL
        .iter()
        .copied()
        .find(|kind| kind.kwd_index() == index)
}

/// The centre of the dungeon-heart block a map paints for `player`, if it
/// paints one.
///
/// A dungeon heart is a 5x5 block of `Dungeon Heart` terrain owned by its
/// Keeper. The player's heart is found by [`LevelMap::heart`], which picks the
/// fullest block; a rival Keeper's is found the same way, filtered to its own
/// ownership byte. The centroid of its heart tiles is the chamber's centre.
fn heart_for(grid: &Grid, player: u8) -> Option<(i32, i32)> {
    let mut sum = (0i64, 0i64);
    let mut count = 0i64;
    for y in 0..grid.height() {
        for x in 0..grid.width() {
            if grid.get(x, y) == Some(Tile::Heart) && grid.owner(x, y) == player {
                sum.0 += x as i64;
                sum.1 += y as i64;
                count += 1;
            }
        }
    }
    if count == 0 {
        None
    } else {
        Some(((sum.0 / count) as i32, (sum.1 / count) as i32))
    }
}

/// The player a `.kld` tile records as its owner, or 0 when it records none.
///
/// Byte 1 of a tile is its owner, a `Players.kld` id: 1 is the Good Player,
/// 2 the Neutral Player and 3 the human Keeper. Only terrain that carries
/// the claimable flag (bit 2 of its `Terrain.kwd` `+0x190` word) takes one;
/// rock, earth, water, seams, fog and the gate variants do not.
///
/// The editor writes the neutral slot on every slab it leaves to nobody, and
/// the Neutral Player is a real `Players.kld` row (`level1Players.kld` names
/// it). A room keeps that id: the core's room list leaves the Neutral Player's
/// rooms out, and the neutral rooms level 7 and level 8 author would otherwise
/// count as the human Keeper's. Claimed path and wall tiles still report no
/// owner, the reading the action point conditions were verified against.
fn slab_owner(tile: LevelTile) -> u8 {
    let owner = tile.flags;
    if owner == 0 || !freedkii_core::terrain_is_claimable(tile.terrain) {
        return 0;
    }
    match tile.terrain {
        10..=25 => owner,
        28 | 29 | 33 | 34 | 37 => owner,
        8 | 9 | 26 | 32 | 36 if owner != 2 => owner,
        _ => 0,
    }
}

fn farthest_walkable(grid: &Grid, from: (i32, i32)) -> Option<(i32, i32)> {
    let mut best = None;
    let mut best_distance = -1;
    for y in 0..grid.height() {
        for x in 0..grid.width() {
            if grid.get(x, y).map(Tile::is_walkable) != Some(true) {
                continue;
            }
            if (x, y) == from {
                continue;
            }
            let distance = (x - from.0).abs() + (y - from.1).abs();
            if distance > best_distance {
                best_distance = distance;
                best = Some((x, y));
            }
        }
    }
    best
}

/// A level file, its terrain and the sibling layers that describe it.
#[derive(Clone, Debug)]
pub struct LoadedLevel {
    /// The `.kld` file that was read.
    pub path: PathBuf,
    /// Which part of a split campaign level this is: 0 for the first map,
    /// 1 for `b`, 2 for `c`.
    pub part: u8,
    /// Its terrain.
    pub map: LevelMap,
    /// Placed creatures, heroes, rooms and objects, when the install ships
    /// `<Name>Things.kld`.
    pub things: Option<ThingsFile>,
    /// Player setup and starting gold, when the install ships
    /// `<Name>Players.kld`.
    pub players: Option<PlayersFile>,
    /// The level's authored script tree, when the install ships
    /// `<Name>Triggers.kld`.
    pub triggers: Option<TriggersFile>,
    /// The level's entry trigger chain, from `<Name>.kwd` record 223's word
    /// at `+0x1180` (`Level+0x12b4`). Zero runs no level chain.
    pub level_entry: u16,
    /// The merged global and level simulation variables, when the install
    /// ships them.
    pub variables: Option<VariablesFile>,
    /// The level's decoded text table, when the install ships
    /// `Data/Text/Default/<LEVEL>.str`.
    pub strings: Option<StringsFile>,
    /// The level's opening briefing, `Data/Text/Default/<LEVEL>_BRIEFING.str`.
    pub briefing: Option<StringsFile>,
    /// The shipped speech subtitles, when `Speech.str` can be read.
    pub speeches: Option<StringsFile>,
}

impl LoadedLevel {
    /// The map's own code, as the original's high-score table writes it: its
    /// file name without the `level` prefix, lower case — `level11C` is `11c`.
    pub fn code(&self) -> Option<String> {
        let stem = self.path.file_stem()?.to_str()?;
        Some(freedkii_core::hiscores::level_code(stem))
    }

    /// The map's own file stem without the trailing `Map`: `level6b`,
    /// `Alcatraz`.
    pub fn name(&self) -> String {
        let stem = self
            .path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default();
        if stem.len() > 3 && stem[stem.len() - 3..].eq_ignore_ascii_case("map") {
            stem[..stem.len() - 3].to_string()
        } else {
            stem.to_string()
        }
    }

    /// Build a single-map game from this map — one of the Setup screen's
    /// skirmish maps or a secret level — instead of a campaign realm.
    ///
    /// The map is read exactly as the campaign reads it; the only difference
    /// is the goal: the map's own trigger tree and rival Keepers run it, and
    /// the campaign's wave clock, Portal Gem objective and descent do not.
    pub fn to_map_world(&self, seed: u64, difficulty: Difficulty) -> Result<World, String> {
        self.to_world(0, seed, difficulty)
            .map(|world| world.as_skirmish(self.name()))
    }

    /// The starting state the level author wrote down.
    ///
    /// The human Keeper in the campaign is the player named `Player` (id 3).
    /// Every Keeper creature that player owns is placed at its authored tile
    /// and level; every good creature becomes a hero, with the named princes
    /// and kings marked as bosses. The computer Keepers a level names are
    /// staged with their own hearts and armies (see [`Scenario::rivals`]).
    pub fn scenario(&self) -> Scenario {
        let human = self.players.as_ref().and_then(PlayersFile::human);
        let player_id = human.map(|player| player.id).unwrap_or(3);
        let mut scenario = Scenario::default();
        if let Some(player) = human {
            scenario.starting_gold = Some(player.starting_gold);
            // Zero is the authored value on most levels and means an empty
            // mana bar, not "use the difficulty default".
            scenario.starting_mana = Some(player.starting_mana.min(freedkii_core::MANA_MAX));
        }
        // A rival Keeper is its own faction: its heart is the 5x5 heart block
        // the map paints in its owner's colour, and its army is every Keeper
        // creature `Things.kld` gives that player. Nine campaign maps ship
        // one or more.
        if let Some(players) = &self.players {
            let grid = self.map.to_grid();
            for player in players.keepers() {
                let id = player.id.max(0) as u8;
                let Some(heart_at) = heart_for(&grid, id) else {
                    continue;
                };
                let mut portal_pool = freedkii_core::PortalPool::new();
                if let Some(variables) = &self.variables {
                    for row in &variables.creature_pools {
                        if row.player == player.id as i32 && row.value > 0 {
                            if let Some(kind) = keeper_creature(row.creature as u8) {
                                portal_pool.add(kind, row.value as u32);
                            }
                        }
                    }
                }
                let mut keeper = PlacedKeeper {
                    id,
                    name: player.name.clone(),
                    personality: player.ai_type,
                    ai_policy: player.ai_policy().raw,
                    gold: player.starting_gold,
                    mana: player.starting_mana,
                    heart_at,
                    creatures: Vec::new(),
                    portal_pool,
                };
                if let Some(things) = &self.things {
                    for creature in things.creatures_of(player.id) {
                        let Some(kind) = keeper_creature(creature.creature_id) else {
                            continue;
                        };
                        keeper.creatures.push(PlacedCreature {
                            kind,
                            level: creature.level.max(1) as u32,
                            at: creature.at,
                            health_percent: creature.health.clamp(1, 100) as u32,
                            gold: creature.gold as u32,
                            trigger: creature.trigger,
                        });
                    }
                }
                scenario.rivals.push(keeper);
            }
        }
        // Wild creatures answer to the neutral player. The map's record 198
        // carries no owner; every campaign realm from the fourth ships some.
        // Two Fairy records (levels 14 and 19) have a hero-only type, which the
        // core has no monster for, so they are left out.
        if let Some(things) = &self.things {
            for creature in things.neutral_creatures() {
                let Some(kind) = keeper_creature(creature.creature_id) else {
                    continue;
                };
                scenario.neutrals.push(PlacedCreature {
                    kind,
                    level: creature.level.max(1) as u32,
                    at: creature.at,
                    health_percent: creature.health.clamp(1, 100) as u32,
                    gold: creature.gold as u32,
                    trigger: creature.trigger,
                });
            }
        }
        if let Some(things) = &self.things {
            for creature in things.creatures_of(player_id) {
                let Some(kind) = keeper_creature(creature.creature_id) else {
                    continue;
                };
                scenario.creatures.push(PlacedCreature {
                    kind,
                    level: creature.level.max(1) as u32,
                    at: creature.at,
                    health_percent: creature.health.clamp(1, 100) as u32,
                    gold: creature.gold as u32,
                    trigger: creature.trigger,
                });
            }
            for good in things.good_creatures() {
                let Some(kind) = hero_kind(good.creature.creature_id) else {
                    continue;
                };
                scenario.heroes.push(PlacedHero {
                    kind,
                    level: good.creature.level.max(1) as u32,
                    at: good.creature.at,
                    health_percent: good.creature.health.clamp(1, 100) as u32,
                    boss: is_lord(good.creature.creature_id),
                    gold: good.creature.gold as u32,
                    trigger: good.creature.trigger,
                    species: good.creature.creature_id,
                });
            }
            // Doors and traps carry the record id the editor writes, which is
            // the 1-based `Doors.kwd` / `Traps.kwd` row, and the player that
            // owns them. Every player's record is staged: a door opens for
            // its owner's side and a trap fires for the other side. The core
            // models only some of those rows; an author-placed door or trap
            // outside them is left for a later pass rather than approximated.
            //
            // Loose gold is `Objects.kwd` rows 1-3, whose money field holds
            // the pile's gold, and the crate rows say in their name what
            // they hold. Other objects (spell books, the special pickups)
            // still need effects the core does not model.
            for thing in &things.things {
                match thing {
                    Thing::Door {
                        at,
                        door_id,
                        player_id: owner,
                    } => {
                        if let Some(kind) = door_kind(*door_id) {
                            scenario.doors.push(PlacedDoor {
                                at: *at,
                                kind,
                                owner: *owner,
                            });
                        }
                    }
                    Thing::Trap {
                        at,
                        shots,
                        trap_id,
                        player_id: owner,
                    } => {
                        if let Some(kind) = trap_kind(*trap_id) {
                            scenario.traps.push(PlacedTrap {
                                at: *at,
                                kind,
                                charges: *shots,
                                owner: *owner,
                            });
                        }
                    }
                    Thing::Object(object) => {
                        if matches!(object.object_id, 1..=3) && object.money > 0 {
                            scenario.gold_piles.push(GoldPile {
                                at: object.at,
                                amount: object.money as u32,
                            });
                        }
                        if let Some(contents) = crate_contents(object.object_id) {
                            scenario.crates.push(Crate {
                                at: object.at,
                                contents,
                            });
                        }
                        // `Objects.kwd` 28 is `Portal Gem`. Action 2 creates
                        // the same thing at an authored tile.
                        if object.object_id == 28 {
                            scenario.portal_gems.push(PortalGem {
                                at: object.at,
                                owner: object.player_id,
                            });
                        }
                        // Rows 117 to 129 are the `Special [ ... ]` pickups.
                        // The original uses one by carrying and dropping it;
                        // the core stages the object and applies its effect on
                        // a click.
                        if matches!(object.object_id, 117..=129) {
                            scenario.specials.push(PlacedSpecial {
                                at: object.at,
                                object_id: object.object_id,
                            });
                        }
                        // `Objects.kwd` record 3 is the spell book; the
                        // object's keeper-spell field is the 1-based
                        // `KeeperSpells.kwd` row it teaches.
                        if object.object_id == 4 {
                            scenario.spellbooks.push(PlacedSpellbook {
                                at: object.at,
                                spell_id: object.keeper_spell_id.clamp(0, 255) as u8,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        scenario
    }

    /// The authored trigger script, when the level ships one. This is what a
    /// restored save and a carried-over campaign level attach to their world.
    pub fn script(&self) -> Option<freedkii_core::script::Script> {
        let triggers = self.triggers.as_ref()?;
        if triggers.nodes.is_empty() {
            return None;
        }
        let mut script = freedkii_core::script::Script::new();
        for node in triggers.nodes.values() {
            script.add(freedkii_core::script::ScriptNode {
                id: node.id,
                next: node.next,
                child: node.child,
                repeats: node.repeats,
                tag: node.tag,
                kind: node.kind,
                params: node.params,
            });
        }
        if let Some(things) = &self.things {
            for thing in &things.things {
                match thing {
                    Thing::ActionPoint {
                        start,
                        end,
                        id,
                        trigger,
                        ..
                    } => {
                        script.action_points.insert(*id, (*start, *end));
                        if *trigger != 0 {
                            script.action_point_triggers.insert(*id, *trigger);
                        }
                    }
                    // A keeper creature's own tree is not part of the level
                    // walk: the original runs it from the creature's tick. The
                    // core marks its nodes so `finish` keeps them out of the
                    // level's roots and the world walks them per creature.
                    Thing::Creature(creature) if creature.trigger != 0 => {
                        if keeper_creature(creature.creature_id).is_some() {
                            script.thing_triggers.insert(creature.trigger);
                        }
                    }
                    // A good creature the map places keeps its tree in the
                    // same word, and so does every party member below.
                    Thing::GoodCreature(good) if good.creature.trigger != 0 => {
                        if hero_kind(good.creature.creature_id).is_some() {
                            script.thing_triggers.insert(good.creature.trigger);
                        }
                    }
                    Thing::HeroParty { id, members, .. } => {
                        let party: Vec<freedkii_core::script::ScriptHero> = members
                            .iter()
                            .filter_map(|member| {
                                let kind = hero_kind(member.creature_id)?;
                                Some(freedkii_core::script::ScriptHero {
                                    kind,
                                    level: member.level.max(1) as u32,
                                    health_percent: member.health.clamp(1, 100) as u32,
                                    at: member.at,
                                    boss: is_lord(member.creature_id),
                                    gold: member.gold as u32,
                                    trigger: member.trigger,
                                    species: member.creature_id,
                                })
                            })
                            .collect();
                        for member in members {
                            if member.trigger != 0 && hero_kind(member.creature_id).is_some() {
                                script.thing_triggers.insert(member.trigger);
                            }
                        }
                        if !party.is_empty() {
                            script.parties.insert(*id, party);
                        }
                    }
                    _ => {}
                }
            }
        }
        script.entry = self.level_entry;
        script.player_triggers = self
            .players
            .as_ref()
            .map(|players| {
                players
                    .players
                    .iter()
                    .filter_map(|player| {
                        (player.trigger != 0).then_some((player.id as u8, player.trigger))
                    })
                    .collect()
            })
            .unwrap_or_default();
        script.human_player = self
            .players
            .as_ref()
            .and_then(PlayersFile::human)
            .map(|player| player.id as u8)
            .unwrap_or(3);
        script.finish();
        for id in 0..=255u8 {
            script.creature_kinds[id as usize] = keeper_creature(id);
        }
        if let Some(strings) = &self.strings {
            script.texts = strings.strings.clone();
        }
        if let Some(speeches) = &self.speeches {
            script.speeches = speeches.strings.clone();
        }
        script.speech_bank = self.speech_bank();
        Some(script)
    }

    /// The level's recorded speech bank, when the install ships one.
    ///
    /// `speech_level1HD.SDT` sits under `Data/Sound/Sfx/speech_level1/` and
    /// holds one recording per `LEVEL1.str` line, in the same order.
    fn speech_bank(&self) -> Option<PathBuf> {
        let maps = self.path.parent()?;
        let data = maps.parent()?.parent()?;
        let mut stem = self.path.file_stem()?.to_str()?.to_ascii_lowercase();
        if let Some(rest) = stem.strip_suffix("map") {
            stem = rest.to_string();
        }
        let directory = data
            .join("Sound")
            .join("Sfx")
            .join(format!("speech_{stem}"));
        for variant in ["HD", "HW"] {
            let path = directory.join(format!("speech_{stem}{variant}.SDT"));
            if path.is_file() {
                return Some(path);
            }
        }
        None
    }

    /// The level's per-level percentage curves, from `GlobalVariables.kwd`
    /// (variable id 65) overlaid with the level's own `Variables.kld`.
    pub fn level_curves(&self) -> freedkii_core::LevelCurves {
        let mut curves = freedkii_core::LevelCurves::default();
        if let Some(variables) = &self.variables {
            for stat in &variables.creature_stats {
                curves.set(stat.stat, stat.level, stat.value);
            }
        }
        curves
    }

    /// Read, decode and turn this level into a world.
    pub fn to_world(&self, level: u32, seed: u64, difficulty: Difficulty) -> Result<World, String> {
        let (grid, heart, gate) = self.map.layout()?;
        let mut world = World::from_scenario_curves(
            level,
            seed,
            difficulty,
            grid,
            heart,
            gate,
            self.scenario(),
            self.level_curves(),
        );
        if let Some(variables) = &self.variables {
            // The original's ceiling and pay cycle, not FreeDKII's guess.
            let mana_max = variables
                .value(variables::id::MAXIMUM_MANA_THRESHOLD)
                .filter(|value| *value >= 10_000)
                .map(|value| value as u32)
                .unwrap_or(MANA_MAX);
            let payday = variables
                .value(variables::id::PAY_DAY_FREQUENCY_SECONDS)
                .filter(|seconds| *seconds > 0)
                .map(|seconds| seconds as u64 * TICKS_PER_SECOND as u64)
                .unwrap_or(PAYDAY_INTERVAL);
            world.configure(mana_max, payday);
            // The `Increase Gold` special's budget is variable 27; `Level17`
            // raises the shipped 10000 to 50000.
            let special_gold = variables
                .value(variables::id::SPECIAL_OBJECT_GOLD)
                .filter(|value| *value > 0)
                .map(|value| value as u32)
                .unwrap_or(SPECIAL_GOLD);
            world.configure_special_gold(special_gold);
            // The Heart's `Increase Gold` capacity is variable 178 (slot 25,
            // `0x6dd630`), shipped as 1000 units and shifted left four by
            // the special. No shipped level overrides it.
            let heart_gold_slots = variables
                .value(variables::id::HEART_INCREASE_GOLD_SLOTS)
                .filter(|value| *value > 0)
                .map(|value| value as u32)
                .unwrap_or(HEART_INCREASE_GOLD_SLOTS);
            world.configure_heart_gold_slots(heart_gold_slots);
            // The original keeps a dungeon supplied with imps even when its
            // level file places none: minimum imps, then one every few
            // seconds until that minimum is met.
            let minimum = variables
                .value(variables::id::MINIMUM_IMP_THRESHOLD)
                .filter(|value| *value > 0)
                .unwrap_or(4) as u32;
            let interval = variables
                .value(variables::id::TIME_BEFORE_FREE_IMP_GENERATED_SECONDS)
                .filter(|seconds| *seconds > 0)
                .map(|seconds| seconds as u64 * TICKS_PER_SECOND as u64)
                .unwrap_or(5 * TICKS_PER_SECOND as u64);
            world.configure_imps(minimum, interval);
            // The training room's cap is a variable as well; the shipped global
            // is 4, and a level may override it like any other rule.
            if let Some(cap) = variables.value(variables::id::TRAINING_ROOM_MAX_EXPERIENCE_LEVEL) {
                world.configure_training_cap(cap as u32);
            }
            // The spell target picker's cone, the word `0x6dd9f6`. The
            // shipped global is 45; `Sec` and `Secret2` override it to 0.
            if let Some(cone) = variables.value(variables::id::SPELL_TARGET_CONE) {
                world.configure_spell_cone(cone);
            }
            // The portal walk schedule, `last + (count^2 + base) * interval`:
            // variable 3 feeds setting slot 3 (25 shipped; level 1 uses 18,
            // `Secret1` 10000), while the interval is setting slot 19 — the
            // level cadence, which the loader writes and no variable feeds.
            let base = variables.value_or(variables::id::PORTAL_WALK_BASE, 25);
            let interval = freedkii_core::PORTAL_WALK_INTERVAL as i32;
            world.configure_portal_schedule(base, interval);
            // The hatchery base is variable 18 (setting slot 18, 16 shipped,
            // overridden nowhere); it paces `run_hatcheries` the way the
            // schedule above paces portal walks.
            let hatchery = variables.value_or(variables::id::HATCHERY_GENERATION_BASE, 16);
            world.configure_hatchery_base(hatchery);
            // The chicken-laying gate, `[player + 0x1c1] < 0x6dd953` at
            // `0x4d3726`: variable 86 feeds the byte, shipped as 12,
            // overridden nowhere. The port applies it as the per-side
            // live-chicken ceiling beside the two-per-tile rule.
            let chicken_cap = variables.value_or(variables::id::CHICKEN_LAYING_CAP, 12);
            world.configure_chicken_cap(chicken_cap);
            // State-15 torture kill probability, the byte at `0x6dda75`:
            // variable 234, shipped as 0.
            let torture_percent =
                variables.value_or(variables::id::TORTURE_DEATH_PERCENT, 0);
            world.configure_torture_death_percent(torture_percent);
            // Condition 73's group ceiling, the low byte of `0x6dda58`.
            if let Some(cap) = variables.value(variables::id::MAXIMUM_GROUP_NUMBER_OF_FOLLOWERS) {
                if cap >= 0 {
                    world.set_group_cap(cap as u32);
                }
            }
        }
        // The level's `AVAILABILITY` rows name the rooms its human Keeper may
        // build and the creatures its portal may recruit. Player 3 is the
        // campaign's human; when `Players.kld` names one, use its id instead.
        let keeper = self
            .players
            .as_ref()
            .and_then(PlayersFile::human)
            .map(|player| player.id.max(0) as u16)
            .unwrap_or(3);
        if let Some(variables) = &self.variables {
            world.set_available_rooms(&variables.available_rooms(keeper));
            // `CREATURE_POOL` rows feed the portal's per-type counts: each
            // row names a `Creatures.kwd` id and how many of that creature
            // the Keeper may still attract. Rows for other players are that
            // player's portal. A level with no row for this Keeper brings
            // nothing, so generated campaign levels keep the old room table.
            if variables
                .creature_pools
                .iter()
                .any(|row| row.player == keeper as i32)
            {
                let mut pool = freedkii_core::PortalPool::new();
                for row in &variables.creature_pools {
                    if row.player == keeper as i32 && row.value > 0 {
                        if let Some(kind) = keeper_creature(row.creature as u8) {
                            pool.add(kind, row.value as u32);
                        }
                    }
                }
                world.set_portal_pool(pool);
            }
            // A level with no availability table at all keeps the previous
            // behaviour (every room and creature); every shipped level ships
            // one, so its rows are the truth.
            if !variables.availability.is_empty() {
                let creatures: Vec<CreatureKind> = variables
                    .available_creatures(keeper)
                    .into_iter()
                    .filter_map(keeper_creature)
                    .collect();
                world.set_available_creatures(&creatures);
                let traps = variables.available_records(variables::KIND_TRAP, keeper);
                let traps: Vec<TrapKind> = TrapKind::ALL
                    .iter()
                    .copied()
                    .filter(|kind| traps.contains(&(kind.kwd_index() as i32)))
                    .collect();
                world.set_available_traps(&traps);
                let doors = variables.available_records(variables::KIND_DOOR, keeper);
                let doors: Vec<DoorKind> = DoorKind::ALL
                    .iter()
                    .copied()
                    .filter(|kind| doors.contains(&(kind.kwd_index() as i32)))
                    .collect();
                world.set_available_doors(&doors);
                let spells = variables.available_records(variables::KIND_SPELL, keeper);
                let spells: Vec<Spell> = Spell::ALL
                    .iter()
                    .copied()
                    .filter(|spell| spells.contains(&(spell.kwd_index() as i32)))
                    .collect();
                world.set_available_spells(&spells);
                // The library studies the realm's `RESEARCH_ORDER` (variable
                // id 17) one step at a time. Only the records this player's
                // availability marks researchable belong in the queue; the
                // rest are already granted (or hidden) and cost nothing.
                world.set_research_order(player_research_order(variables, keeper));
                // Availability is per player, so every rival Keeper gets the
                // rooms, spells, traps and doors its own rows open, and its
                // library studies the steps its own rows leave researchable.
                if let Some(players) = &self.players {
                    for player in players.keepers() {
                        // `keepers()` lists ids 4 and up, so the cast is safe.
                        let rows = player.id as u16;
                        let spell_ids = variables.available_records(variables::KIND_SPELL, rows);
                        let trap_ids = variables.available_records(variables::KIND_TRAP, rows);
                        let door_ids = variables.available_records(variables::KIND_DOOR, rows);
                        let spells: Vec<Spell> = Spell::ALL
                            .iter()
                            .copied()
                            .filter(|spell| spell_ids.contains(&(spell.kwd_index() as i32)))
                            .collect();
                        let traps: Vec<TrapKind> = TrapKind::ALL
                            .iter()
                            .copied()
                            .filter(|kind| trap_ids.contains(&(kind.kwd_index() as i32)))
                            .collect();
                        let doors: Vec<DoorKind> = DoorKind::ALL
                            .iter()
                            .copied()
                            .filter(|kind| door_ids.contains(&(kind.kwd_index() as i32)))
                            .collect();
                        world.set_rival_availability(
                            rows as u8,
                            &variables.available_rooms(rows),
                            &spells,
                            &traps,
                            &doors,
                            player_research_order(variables, rows),
                        );
                    }
                }
                // The Temple matches the creatures dropped into it against
                // the realm's `SACRIFICES_ID` rows (variable id 43). The
                // global table ships all sixteen; no level overrides it.
                let recipes: Vec<SacrificeRecipe> = variables
                    .sacrifices
                    .iter()
                    .map(|recipe| SacrificeRecipe {
                        items: [
                            SacrificeItem {
                                kind: recipe.type1,
                                id: recipe.id1,
                            },
                            SacrificeItem {
                                kind: recipe.type2,
                                id: recipe.id2,
                            },
                            SacrificeItem {
                                kind: recipe.type3,
                                id: recipe.id3,
                            },
                        ],
                        reward: recipe.reward,
                        reward_id: recipe.reward_value,
                        speech: recipe.speech,
                    })
                    .collect();
                world.set_sacrifices(&recipes);
            }
        }
        if let Some(script) = self.script() {
            world.install_script(script);
        }
        world.level_code = self.code();
        world.map_part = self.part;
        Ok(world)
    }
}

/// The library steps one player's own availability rows allow.
///
/// The realm's `RESEARCH_ORDER` (variable id 17) lists the objects its library
/// may study, in order, with a cost. `AVAILABILITY` is per player, so a step
/// belongs in this queue only when *this* player's rows mark it researchable;
/// rows that are merely hidden, locked or already granted are dropped. The
/// table's kinds are 1 room, 2 creature, 3 trap and 4 spell, so its 4 is a
/// spell while availability's 4 is a door.
fn player_research_order(variables: &VariablesFile, player: u16) -> Vec<WorldResearchStep> {
    let mut order = Vec::new();
    for step in &variables.research_order {
        let target = match step.kind {
            1 => RoomKind::from_kwd_index(step.type_id as u32).map(ResearchTarget::Room),
            2 => keeper_creature(step.type_id as u8).map(ResearchTarget::Creature),
            3 => TrapKind::ALL
                .iter()
                .copied()
                .find(|kind| i32::from(kind.kwd_index()) == step.type_id)
                .map(ResearchTarget::Trap),
            4 => Spell::ALL
                .iter()
                .copied()
                .find(|spell| i32::from(spell.kwd_index()) == step.type_id)
                .map(ResearchTarget::Spell),
            _ => None,
        };
        let kind = match step.kind {
            1 => variables::KIND_ROOM,
            2 => variables::KIND_CREATURE,
            3 => variables::KIND_TRAP,
            4 => variables::KIND_SPELL,
            _ => continue,
        };
        if !variables
            .researchable_records(kind, player)
            .contains(&step.type_id)
        {
            continue;
        }
        if let Some(target) = target {
            order.push(WorldResearchStep {
                target,
                points: step.points.max(0) as u32,
            });
        }
    }
    order
}

/// `Data/Settings/HiScores.dat`, given the install's `Data/editor/maps`.
///
/// Only a file that already exists is returned: every install ships one, and
/// FreeDKII does not invent the directory or the file.
pub fn hiscores_path(maps: &Path) -> Option<PathBuf> {
    let data = maps.parent()?.parent()?;
    read_named_file(&data.join("Settings"), "HiScores.dat").map(|(path, _)| path)
}

/// Offer a won realm to the install's high-score table and rewrite it.
///
/// Returns the place the score took, counting from one, or `None` when the
/// table was not beaten or the install ships no table to write.
pub fn record_score(maps: &Path, score: u32, name: &str, code: &str) -> Option<usize> {
    // The shipped table is read, never written: it is the original's file and
    // the install belongs to the player. New rows go to a table of the port's
    // own, seeded from the shipped one so the list reads the same.
    let seed = std::fs::read(hiscores_path(maps)?).ok()?;
    let path = user_hiscores_path()?;
    let bytes = std::fs::read(&path).unwrap_or(seed);
    let mut rows = freedkii_core::hiscores::parse(&bytes);
    let row = freedkii_core::hiscores::HighScore {
        score,
        name: name.to_string(),
        level: code.to_string(),
    };
    let place = freedkii_core::hiscores::offer(&mut rows, row)? + 1;
    let encoded = freedkii_core::hiscores::encode(&rows);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok()?;
    }
    std::fs::write(&path, encoded).ok()?;
    Some(place)
}

/// The port's own high-score table, beside the user's data rather than in the
/// install.
///
/// `FREE_DKII_SCORES` names the file outright (the tests and a portable run
/// use it); otherwise it is `$XDG_DATA_HOME/freedkii/hiscores.dat` or
/// `~/.local/share/freedkii/hiscores.dat`.
pub fn user_hiscores_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("FREE_DKII_SCORES") {
        if !path.is_empty() {
            return Some(PathBuf::from(path));
        }
    }
    let data = match std::env::var_os("XDG_DATA_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".local").join("share"),
    };
    Some(data.join("freedkii").join("hiscores.dat"))
}

/// Find the map file for 0-based campaign level `level`.
///
/// The shipped names are `level1` … `Level20` with a letter suffix for the
/// missions the original splits over several maps. The first part wins, so
/// level 6 is `Level6a` and level 11 is `level11A`. Matching is
/// case-insensitive because the install mixes both spellings.
pub fn find(dir: &Path, level: u32) -> Option<PathBuf> {
    parts(dir, level).into_iter().next()
}

/// Every map part of campaign level `level`, in play order.
///
/// A realm the original splits over several missions ships one map per part:
/// `Level6a`/`Level6b`, `level11A`/`level11B`/`level11C` and
/// `Level15a`/`level15b`. An unsuffixed map is the first part, then `a`, `b`,
/// `c`. Matching is case-insensitive because the install mixes both
/// spellings.
pub fn parts(dir: &Path, level: u32) -> Vec<PathBuf> {
    let want = format!("level{}", level + 1);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(u8, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let stem = stem.to_ascii_lowercase();
        let Some(rest) = stem.strip_prefix(&want) else {
            continue;
        };
        // `<level>Map` (no suffix) is rank 0, then `<level>aMap`.
        let Some(part) = rest.strip_suffix("map") else {
            continue;
        };
        let rank = match part.chars().next() {
            None => 0,
            Some(letter) if part.len() == 1 && letter.is_ascii_alphabetic() => {
                letter as u8 - b'a' + 1
            }
            _ => continue,
        };
        found.push((rank, path));
    }
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, path)| path).collect()
}

/// How many maps the campaign level is split over. Zero when the install has
/// no map for it.
pub fn part_count(dir: &Path, level: u32) -> u8 {
    parts(dir, level).len().min(u8::MAX as usize) as u8
}

/// Every map in an install's `Data/editor/maps`, sorted by name.
///
/// That is the campaign's twenty realms (some split over two or three maps),
/// the five secret levels and the Setup screen's skirmish maps: every
/// `<name>Map.kld` with its sibling layers. `FrontEnd3DLevel` is the front
/// end's own scene rather than a playable map, so it is left out.
pub fn map_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("kld"))
        {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if stem.len() <= 3 || !stem[stem.len() - 3..].eq_ignore_ascii_case("map") {
            continue;
        }
        let name = &stem[..stem.len() - 3];
        if name.eq_ignore_ascii_case("FrontEnd3DLevel") {
            continue;
        }
        if !names.iter().any(|known| known.eq_ignore_ascii_case(name)) {
            names.push(name.to_string());
        }
    }
    names.sort_by_key(|name| name.to_ascii_lowercase());
    names
}

/// Read one shipped map by name, case-insensitively — `level6b`, `Alcatraz`,
/// `King Of The Hill`.
pub fn load_named(dir: &Path, name: &str) -> Result<LoadedLevel, String> {
    let want = name.trim();
    let want_stem = if want.len() > 3 && want[want.len() - 3..].eq_ignore_ascii_case("map") {
        want.to_string()
    } else {
        format!("{want}Map")
    };
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("kld"))
        {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if stem.eq_ignore_ascii_case(&want_stem) {
            return read_level(path, 0);
        }
    }
    Err(format!("no map named '{name}' in {}", dir.display()))
}

/// Read one campaign level from `Data/editor/maps`.
pub fn load(dir: &Path, level: u32) -> Result<LoadedLevel, String> {
    let path = find(dir, level)
        .ok_or_else(|| format!("no map file for level {} in {}", level + 1, dir.display()))?;
    read_level(path, 0)
}

/// Read one part of a split campaign level: part 0 is the first map the level
/// ships, 1 the next, and so on.
pub fn load_part(dir: &Path, level: u32, part: u8) -> Result<LoadedLevel, String> {
    let path = parts(dir, level)
        .into_iter()
        .nth(part as usize)
        .ok_or_else(|| {
            format!(
                "level {} has no part {} in {}",
                level + 1,
                part,
                dir.display()
            )
        })?;
    read_level(path, part)
}

fn read_level(path: PathBuf, part: u8) -> Result<LoadedLevel, String> {
    let dir = path
        .parent()
        .ok_or_else(|| format!("{}: not inside a directory", path.display()))?;
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let map = LevelMap::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;

    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| format!("{}: not a named file", path.display()))?;
    let prefix = if stem.to_ascii_lowercase().ends_with("map") && stem.len() > 3 {
        &stem[..stem.len() - 3]
    } else {
        stem
    };
    let things = read_sibling(dir, prefix, "Things.kld")?
        .map(|(path, bytes)| {
            ThingsFile::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))
        })
        .transpose()?;
    let players = read_sibling(dir, prefix, "Players.kld")?
        .map(|(path, bytes)| {
            PlayersFile::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))
        })
        .transpose()?;
    let triggers = read_sibling(dir, prefix, "Triggers.kld")?
        .map(|(path, bytes)| {
            TriggersFile::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))
        })
        .transpose()?;
    let level_entry = read_sibling(dir, prefix, ".kwd")?
        .and_then(|(_, bytes)| data::level_entry(&bytes))
        .unwrap_or(0);
    let level_variables = read_sibling(dir, prefix, "Variables.kld")?
        .map(|(path, bytes)| {
            VariablesFile::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))
        })
        .transpose()?;
    let global_variables = dir
        .parent()
        .and_then(|editor| read_named_file(editor, "GlobalVariables.kwd"))
        .map(|(path, bytes)| {
            VariablesFile::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))
        })
        .transpose()?;
    let variables = match (global_variables, level_variables) {
        (Some(global), Some(level)) => Some(VariablesFile::over(global, &level)),
        (Some(global), None) => Some(global),
        (None, Some(level)) => Some(level),
        (None, None) => None,
    };
    let text_prefix = prefix.to_ascii_uppercase();
    let (strings, speeches) = match text::level_strings(dir, &text_prefix) {
        Some((strings, speeches)) => (Some(strings), Some(speeches)),
        None => (None, None),
    };
    let briefing = text::briefing_strings(dir, &text_prefix);
    Ok(LoadedLevel {
        path,
        part,
        map,
        things,
        players,
        triggers,
        level_entry,
        variables,
        strings,
        briefing,
        speeches,
    })
}

/// Read an exact file name in a directory, matching case-insensitively.
fn read_named_file(dir: &Path, name: &str) -> Option<(PathBuf, Vec<u8>)> {
    let want = name.to_ascii_lowercase();
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        if entry.file_name().to_string_lossy().to_ascii_lowercase() != want {
            continue;
        }
        let path = entry.path();
        let bytes = std::fs::read(&path).ok()?;
        return Some((path, bytes));
    }
    None
}

/// Read the sibling layer next to a map, matching the name case-insensitively
/// because the install mixes `level2Things.kld` and `Level13Things.kld`.
fn read_sibling(
    dir: &Path,
    prefix: &str,
    suffix: &str,
) -> Result<Option<(PathBuf, Vec<u8>)>, String> {
    let want = format!("{prefix}{suffix}").to_ascii_lowercase();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return Ok(None),
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name != want {
            continue;
        }
        let path = entry.path();
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        return Ok(Some((path, bytes)));
    }
    Ok(None)
}

/// Find a `maps` directory without being told where the install is.
///
/// Looks at `FREEDKII_DATA` (either the data directory itself or the game
/// directory above it), the working directory, its parent and grandparent,
/// and the executable's ancestors, in that order.
pub fn autodetect() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = std::env::var("FREEDKII_DATA") {
        roots.push(PathBuf::from(dir));
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd.clone());
        if let Some(parent) = cwd.parent() {
            roots.push(parent.to_path_buf());
            if let Some(grandparent) = parent.parent() {
                roots.push(grandparent.to_path_buf());
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(Path::to_path_buf);
        for _ in 0..4 {
            let Some(current) = dir else { break };
            roots.push(current.clone());
            dir = current.parent().map(Path::to_path_buf);
        }
    }
    for root in roots {
        for sub in ["editor/maps", "Data/editor/maps"] {
            let candidate = root.join(sub);
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    None
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(width: u32, height: u32, fill: u8) -> Vec<u8> {
        let mut bytes = vec![0u8; HEADER_SIZE + width as usize * height as usize * 4];
        bytes[0..4].copy_from_slice(&100u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&4u32.to_le_bytes());
        let size = bytes.len() as u32;
        bytes[8..12].copy_from_slice(&size.to_le_bytes());
        bytes[12..16].copy_from_slice(&101u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&8u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&width.to_le_bytes());
        bytes[24..28].copy_from_slice(&height.to_le_bytes());
        bytes[28..32].copy_from_slice(&(width * height * 4).to_le_bytes());
        bytes[32..36].copy_from_slice(&(width * height * 4).to_le_bytes());
        for tile in bytes[HEADER_SIZE..].chunks_exact_mut(4) {
            tile[0] = fill;
            tile[1] = 1;
            tile[2] = 1;
            tile[3] = 1;
        }
        bytes
    }

    #[test]
    fn parses_dimensions_and_tiles() {
        let bytes = build(4, 3, 2);
        let map = LevelMap::parse(&bytes).unwrap();
        assert_eq!(map.width(), 4);
        assert_eq!(map.height(), 3);
        assert_eq!(map.tiles().len(), 12);
        assert_eq!(map.get(3, 2).unwrap().terrain, 2);
        assert_eq!(map.get(4, 0), None);
    }

    #[test]
    fn map_owners_become_grid_owners() {
        let mut bytes = build(4, 1, 9);
        let tiles = &mut bytes[HEADER_SIZE..];
        // Rock owned by player 3 is not a slab and carries no owner.
        tiles[0] = 2;
        tiles[1] = 3;
        // Reinforced wall owned by player 3.
        tiles[4] = 9;
        tiles[5] = 3;
        // Claimed path owned by the editor's neutral slot, then by player 1.
        tiles[8] = 8;
        tiles[9] = 2;
        tiles[12] = 8;
        tiles[13] = 1;
        let grid = LevelMap::parse(&bytes).unwrap().to_grid();
        assert_eq!(grid.owner(0, 0), 0);
        assert_eq!(grid.owner(1, 0), 3);
        assert_eq!(grid.owner(2, 0), 0);
        assert_eq!(grid.owner(3, 0), 1);
    }

    #[test]
    fn a_neutral_room_keeps_the_neutral_players_id() {
        // A Lair on the editor's neutral slot, then a claimed path on it.
        let mut bytes = build(2, 1, 9);
        let tiles = &mut bytes[HEADER_SIZE..];
        tiles[0] = 11;
        tiles[1] = 2;
        tiles[4] = 8;
        tiles[5] = 2;
        let grid = LevelMap::parse(&bytes).unwrap().to_grid();
        assert_eq!(
            grid.owner(0, 0),
            2,
            "a room on the neutral slot belongs to the Neutral Player"
        );
        assert_eq!(grid.owner(1, 0), 0, "neutral path still reports no owner");
    }

    #[test]
    fn claimable_terrain_codes_match_the_flag_word() {
        let flag_rows: Vec<u8> = TERRAIN_FLAGS
            .iter()
            .enumerate()
            .filter(|(_, word)| **word & 0x4 != 0)
            .map(|(index, _)| index as u8 + 1)
            .collect();
        assert_eq!(flag_rows.len(), 27);
        for code in 0..=39u8 {
            assert_eq!(
                freedkii_core::terrain_is_claimable(code),
                flag_rows.contains(&code),
                "terrain code {code}"
            );
        }
        // Only claimable terrain takes a map owner: Rock 2 stays unowned,
        // and the shipped bridge 26 and claimable room 11 report theirs.
        assert_eq!(
            slab_owner(LevelTile {
                terrain: 2,
                flags: 3,
                value: 0,
                variant: 0
            }),
            0
        );
        assert_eq!(
            slab_owner(LevelTile {
                terrain: 26,
                flags: 1,
                value: 0,
                variant: 0
            }),
            1
        );
        assert_eq!(
            slab_owner(LevelTile {
                terrain: 9,
                flags: 3,
                value: 0,
                variant: 0
            }),
            3
        );
        assert_eq!(
            slab_owner(LevelTile {
                terrain: 28,
                flags: 1,
                value: 0,
                variant: 0
            }),
            1,
            "a hero gate keeps its authored Good Player owner"
        );
        assert_eq!(
            slab_owner(LevelTile {
                terrain: 8,
                flags: 2,
                value: 0,
                variant: 0
            }),
            0,
            "neutral claimed path still reports no owner"
        );
    }

    #[test]
    fn terrain_flags_are_the_shipped_words() {
        assert_eq!(TERRAIN_FLAGS.len(), TERRAIN_NAMES.len());
        // Spot checks across the table, including the two records that share
        // their name prefix and the one word no other row repeats.
        assert_eq!(TERRAIN_FLAGS[0], 0x1105_0043, "Impenetrable Rock");
        assert_eq!(TERRAIN_FLAGS[3], 0x1110_1082, "Water");
        assert_eq!(TERRAIN_FLAGS[4], 0x1108_1102, "Lava");
        assert_eq!(TERRAIN_FLAGS[11], 0x2000_0034, "Portal");
        assert_eq!(TERRAIN_FLAGS[13], 0x3000_0034, "Dungeon Heart");
        assert_eq!(TERRAIN_FLAGS[29], 0x0105_0043, "Edge of Map");
        assert_eq!(TERRAIN_FLAGS[37], 0x1000_000b, "Claim Scan");
    }

    #[test]
    fn terrain_flag_groups_match_the_shipped_rows() {
        let count = |bit: u32| TERRAIN_FLAGS.iter().filter(|word| *word & bit != 0).count();
        assert_eq!(count(0x4), 27, "bit 2");
        assert_eq!(count(0x20), 22, "bit 5");
        assert_eq!(count(0x1000_0000), 27, "bit 28");
        assert_eq!(count(0x2000_0000), 16, "bit 29");
    }

    #[test]
    fn terrain_flag_words_compose_from_a_shared_base() {
        // Gold is Rock plus `0x11000000`; Claim Scan is Fog Of War plus
        // `0x10000000`; Edge of Map is Impenetrable Rock minus `0x10000000`.
        assert_eq!(TERRAIN_FLAGS[5], TERRAIN_FLAGS[1] | 0x1100_0000);
        assert_eq!(TERRAIN_FLAGS[37], TERRAIN_FLAGS[26] | 0x1000_0000);
        assert_eq!(TERRAIN_FLAGS[29], TERRAIN_FLAGS[0] & !0x1000_0000);
        // The Portal keeps a room's low word but swaps bit 28 for bit 29.
        assert_eq!(TERRAIN_FLAGS[11], TERRAIN_FLAGS[9] & !0x1000_0000);
        assert_eq!(TERRAIN_FLAGS[11] & 0x1000_0000, 0);
        assert!(TERRAIN_FLAGS.iter().all(|word| *word != 0));
    }

    #[test]
    fn terrain_codes_are_the_table_offset_by_one() {
        // The border and fill proof: code 30 is "Edge of Map", code 1 is
        // "Impenetrable Rock", code 14 is "Dungeon Heart".
        assert_eq!(terrain_name(30), Some("Edge of Map"));
        assert_eq!(terrain_name(1), Some("Impenetrable Rock"));
        assert_eq!(terrain_name(14), Some("Dungeon Heart"));
        assert_eq!(terrain_name(0), None);
        assert_eq!(terrain_name(39), None);
        assert_eq!(tile_for(1), Tile::Rock);
        assert_eq!(tile_for(14), Tile::Heart);
        assert_eq!(tile_for(12), Tile::Portal);
        assert_eq!(tile_for(33), Tile::HeroGate);
        assert_eq!(tile_for(6), Tile::Gold);
        assert_eq!(tile_for(7), Tile::Gems);
    }

    #[test]
    fn a_won_realm_enters_the_port_table_not_the_installs() {
        let root = std::env::temp_dir().join(format!("freedkii-hiscores-{}", std::process::id()));
        let ours = root.join("user-hiscores.dat");
        std::env::set_var("FREE_DKII_SCORES", &ours);
        let maps = root.join("Data").join("editor").join("maps");
        let settings = root.join("Data").join("Settings");
        std::fs::create_dir_all(&maps).expect("create maps");
        std::fs::create_dir_all(&settings).expect("create settings");
        let full: Vec<freedkii_core::hiscores::HighScore> = (0..10)
            .map(|index| freedkii_core::hiscores::HighScore {
                score: (10 - index) * 10,
                name: "Dev".to_string(),
                level: "1".to_string(),
            })
            .collect();
        let table = freedkii_core::hiscores::encode(&full);
        std::fs::write(settings.join("HiScores.dat"), &table).expect("write table");

        assert_eq!(record_score(&maps, 1_000, "Player", "11c"), Some(1));
        let bytes = std::fs::read(&ours).expect("read the port's table");
        let rows = freedkii_core::hiscores::parse(&bytes);
        assert_eq!(rows[0].name, "Player");
        assert_eq!(rows[0].level, "11c");
        assert_eq!(rows[1].score, 100);
        assert_eq!(
            std::fs::read(settings.join("HiScores.dat")).expect("read table"),
            table,
            "the install's own table is left exactly as it shipped"
        );

        // A score below the table's lowest changes nothing.
        assert_eq!(record_score(&maps, 5, "Player", "2"), None);
        assert_eq!(
            std::fs::read(&ours).expect("read the port's table"),
            bytes
        );
        std::env::remove_var("FREE_DKII_SCORES");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn rejects_bad_headers() {
        assert_eq!(LevelMap::parse(&[0u8; 8]).unwrap_err(), KldError::TooShort);

        let mut bytes = build(2, 2, 1);
        bytes[0] = 99;
        assert!(matches!(
            LevelMap::parse(&bytes).unwrap_err(),
            KldError::BadId(99)
        ));

        let mut bytes = build(2, 2, 1);
        bytes[4] = 9;
        assert!(matches!(
            LevelMap::parse(&bytes).unwrap_err(),
            KldError::BadVersion(9)
        ));

        let mut bytes = build(2, 2, 1);
        bytes[8] = 0xFF;
        assert!(matches!(
            LevelMap::parse(&bytes).unwrap_err(),
            KldError::LengthMismatch { .. }
        ));

        let mut bytes = build(2, 2, 1);
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        let size = bytes.len() as u32;
        bytes[8..12].copy_from_slice(&size.to_le_bytes());
        assert!(matches!(
            LevelMap::parse(&bytes).unwrap_err(),
            KldError::PayloadMismatch { .. }
        ));
    }

    #[test]
    fn finds_heart_and_gate_and_builds_a_world() {
        let (w, h) = (9u32, 7u32);
        let mut bytes = build(w, h, 1);
        let put = |bytes: &mut Vec<u8>, x: u32, y: u32, code: u8| {
            let at = HEADER_SIZE + ((y * w + x) as usize) * 4;
            bytes[at] = code;
        };
        for y in 1..6 {
            for x in 3..8 {
                put(&mut bytes, x, y, 14);
            }
        }
        put(&mut bytes, 8, 1, 33);
        let map = LevelMap::parse(&bytes).unwrap();
        assert_eq!(map.heart(), Some((5, 3)));
        assert_eq!(map.gate(), Some((8, 1)));
        let world = map.to_world(0, 7, Difficulty::Normal).unwrap();
        assert_eq!(world.heart_at, (5, 3));
        assert_eq!(world.gate_at, (8, 1));
        assert_eq!(world.grid.width(), 9);
        assert_eq!(world.grid.height(), 7);
    }

    #[test]
    fn a_map_without_a_gate_gets_one_far_from_the_heart() {
        let (w, h) = (10u32, 4u32);
        let mut bytes = build(w, h, 1);
        let at = HEADER_SIZE + ((1 * w + 1) as usize) * 4;
        bytes[at] = 14;
        // Open a walkable strip along the bottom.
        for x in 0..w {
            let at = HEADER_SIZE + ((3 * w + x) as usize) * 4;
            bytes[at] = 3;
        }
        let map = LevelMap::parse(&bytes).unwrap();
        let world = map.to_world(0, 1, Difficulty::Normal).unwrap();
        assert!(world.gate_at.0 >= 8);
        assert_eq!(
            world.grid.get(world.gate_at.0, world.gate_at.1),
            Some(Tile::HeroGate)
        );
    }
}
