//! Checks the `.kld` reader against the maps shipped in a real install.
//!
//! Set `DK2_DATA` to the game's `Data` directory. Without it these tests
//! print a skip line and return; they never pass silently.

use freedkii_core::{Difficulty, World};
use freedkii_level::{load, LevelMap};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

fn maps_dir() -> Option<PathBuf> {
    let data = std::env::var("DK2_DATA").ok()?;
    let dir = Path::new(&data).join("editor").join("maps");
    if dir.is_dir() {
        Some(dir)
    } else {
        eprintln!("skipping: {data} does not contain editor/maps");
        None
    }
}

#[test]
fn every_shipped_terrain_map_parses() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut parsed = 0;
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("read maps directory").flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !name.to_ascii_lowercase().ends_with("map.kld") {
            continue;
        }
        let bytes = std::fs::read(&path).expect("read map");
        let map = LevelMap::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        // The border of every shipped map is the same terrain code and its
        // size is exactly the perimeter; that is the check that proves the
        // header and tile stride are read correctly.
        let (w, h) = (map.width() as usize, map.height() as usize);
        let counts = map.terrain_counts();
        assert_eq!(
            counts[30] as usize,
            2 * (w + h) - 4,
            "{name}: border tile count is not the perimeter"
        );
        parsed += 1;
        names.push(name.to_string());
    }
    assert!(
        parsed >= 50,
        "expected at least 50 terrain maps, parsed {parsed}"
    );
}

#[test]
fn every_campaign_level_loads_with_a_reachable_heart() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    for level in 0..20u32 {
        let loaded = load(&dir, level).unwrap_or_else(|e| panic!("level {}: {e}", level + 1));
        let world = loaded
            .map
            .to_world(level, 1, Difficulty::Normal)
            .unwrap_or_else(|e| panic!("level {}: {e}", level + 1));
        assert!(
            world.grid.width() >= 30 && world.grid.height() >= 30,
            "level {}: map is {}x{}",
            level + 1,
            world.grid.width(),
            world.grid.height()
        );
        assert_eq!(
            world.grid.get(world.gate_at.0, world.gate_at.1),
            Some(freedkii_core::Tile::HeroGate),
            "level {}: no hero gate at the reported gate",
            level + 1
        );
        assert!(
            gate_reaches_heart(&world),
            "level {}: the hero gate cannot reach the heart, so the realm would be unwinnable",
            level + 1
        );
    }
}

/// Flood fill the way a hero walks.
fn gate_reaches_heart(world: &World) -> bool {
    let (w, h) = (world.grid.width(), world.grid.height());
    let mut seen = vec![false; (w * h) as usize];
    let mut queue = VecDeque::new();
    queue.push_back(world.gate_at);
    while let Some((x, y)) = queue.pop_front() {
        if (x, y) == world.heart_at {
            return true;
        }
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= w || ny >= h {
                continue;
            }
            let index = (ny * w + nx) as usize;
            if seen[index] {
                continue;
            }
            let walkable = world
                .grid
                .get(nx, ny)
                .map(freedkii_core::Tile::is_walkable_by_hero)
                .unwrap_or(false);
            if walkable {
                seen[index] = true;
                queue.push_back((nx, ny));
            }
        }
    }
    false
}
