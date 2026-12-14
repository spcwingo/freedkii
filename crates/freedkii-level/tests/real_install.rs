//! Checks the `.kld` reader against the maps shipped in a real install.
//!
//! Set `DK2_DATA` to the game's `Data` directory. Without it these tests
//! print a skip line and return; they never pass silently.

use freedkii_core::{
    CreatureKind, Difficulty, DoorKind, Outcome, ResearchStep, ResearchTarget, RoomKind,
    SacrificeRecipe, Spell, TempleReward, Tile, World,
};
use freedkii_level::{load, load_named, LevelMap, Thing, TriggersFile};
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

/// The spell target picker's cone is variable 187. The shipped global row
/// carries 45; `Sec` and `Secret2` ship their own `Variables.kld` that set it
/// to 0, and the global-plus-level merge is what carries that into the world.
#[test]
fn the_spell_cone_comes_from_the_merged_variables() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let level1 = load(&dir, 0).expect("level 1");
    let variables = level1.variables.as_ref().expect("level 1 variables");
    assert_eq!(
        variables.value(freedkii_level::variables::id::SPELL_TARGET_CONE),
        Some(45),
        "the shipped global cone"
    );
    let world = level1
        .to_world(1, 11, Difficulty::Normal)
        .expect("level 1 world");
    assert_eq!(world.spell_cone, 45, "the world carries the shipped cone");

    for name in ["Sec", "Secret2"] {
        let level = load_named(&dir, name).unwrap_or_else(|error| panic!("{name}: {error}"));
        let variables = level.variables.as_ref().expect("merged variables");
        assert_eq!(
            variables.value(freedkii_level::variables::id::SPELL_TARGET_CONE),
            Some(0),
            "{name} sets the cone to zero"
        );
    }
}

/// The hatchery's laying base is game setting slot 18, fed by
/// `GlobalVariables.kwd` record 18: record ids reach the dispatcher
/// unchanged, so variable N writes slot N (`0x510b1d` writes `0x6dd614` for
/// variable 18), the shipped record carries 16, and no shipped level
/// overrides it. The portal walk's `last + (count^2 + base) * interval`
/// schedule is likewise shipped: slot 3 from variable 3 (25 globally, but
/// level 1 uses 18, levels 2 and 3 use 20 and 22, `Level10` 30 and
/// `Secret1` 10000), while the interval is slot 19 — the level cadence,
/// written by the loader and fed by no variable. Variable 19 ships nowhere
/// and variable 21's 4 is a different slot.
#[test]
fn the_setting_slots_come_from_their_variables() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let names = freedkii_level::map_names(&dir);
    assert!(!names.is_empty(), "shipped maps to check");
    let mut saw = std::collections::BTreeMap::new();
    for name in &names {
        let level = load_named(&dir, name).unwrap_or_else(|error| panic!("{name}: {error}"));
        let variables = level.variables.as_ref().expect("merged variables");
        assert_eq!(
            variables.value(freedkii_level::variables::id::HATCHERY_GENERATION_BASE),
            Some(freedkii_core::HATCHERY_BASE as i32),
            "{name}: the shipped hatchery base"
        );
        saw.insert(
            name.clone(),
            variables.value(freedkii_level::variables::id::PORTAL_WALK_BASE),
        );
        // Levels not in the retune list below ride the shipped 25.
        if !matches!(
            name.as_str(),
            "level1" | "level2" | "level3" | "Level10" | "Secret1"
        ) {
            assert_eq!(
                variables.value(freedkii_level::variables::id::PORTAL_WALK_BASE),
                Some(freedkii_core::PORTAL_WALK_BASE as i32),
                "{name}: the shipped walk base"
            );
        }
        assert_eq!(
            variables.value(freedkii_level::variables::id::UNIDENTIFIED_COOLDOWN),
            Some(4),
            "{name}: the shipped slot-21 cooldown, not the walk interval"
        );
        assert_eq!(
            variables.value(freedkii_level::variables::id::PORTAL_ATTRACTION_INTERVAL),
            None,
            "{name}: file record 19 ships nowhere and feeds nothing"
        );
        assert_eq!(
            variables.value(freedkii_level::variables::id::IMPASSABLE_TILE_DIG_VALUE),
            Some(25),
            "{name}: the shipped impassable-tile dig value"
        );
        assert_eq!(
            variables.value(freedkii_level::variables::id::CHICKEN_LAYING_CAP),
            Some(freedkii_core::CHICKEN_CAP_PER_SIDE as i32),
            "{name}: the shipped chicken gate"
        );
    }
    // Five shipped levels retune the walk base; everything else rides the
    // globals, and the interval is the level cadence rather than a variable.
    for (name, base) in [("level1", 18), ("level2", 20), ("level3", 22)] {
        assert_eq!(saw.get(name), Some(&Some(base)), "{name} retunes the base");
    }
    assert_eq!(saw.get("Level10"), Some(&Some(30)), "Level10 retunes the base");
    // `Secret1`'s 10000 all but disables the walk: one arrival every 40000
    // ticks.
    assert_eq!(saw.get("Secret1"), Some(&Some(10000)), "Secret1 retunes the base");
    // The loader carries the merged schedule into the world the same way it
    // carries the spell cone.
    let level1 = load_named(&dir, "level1").expect("level 1");
    let world = level1
        .to_world(1, 11, Difficulty::Normal)
        .expect("level 1 world");
    assert_eq!(world.portal_walk_base, 18, "level 1's walk base");
    assert_eq!(
        world.portal_walk_interval,
        freedkii_core::PORTAL_WALK_INTERVAL,
        "the shipped interval everywhere"
    );
    assert_eq!(
        world.chicken_cap,
        freedkii_core::CHICKEN_CAP_PER_SIDE,
        "the shipped chicken gate everywhere"
    );
}

/// The level file's entry word and each player's trigger word are the real
/// chains the original runs; the rest of a map's unreferenced roots are not.
#[test]
fn level_files_name_their_entry_and_player_chains() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let level1 = load(&dir, 0).expect("level 1");
    assert_eq!(level1.level_entry, 89, "level 1's entry condition");
    let script = level1.script().expect("level 1 trigger tree");
    assert_eq!(script.entry, 89);
    assert_eq!(script.player_triggers, vec![(3, 1)], "player 3's chain");

    // mpd3 names no level entry; its whole authored script hangs off player
    // 3's trigger, the chain that carries 19 -> 52 -> 73 -> score -> win.
    let mpd3 = load_named(&dir, "mpd3").expect("mpd3");
    assert_eq!(mpd3.level_entry, 0);
    let script = mpd3.script().expect("mpd3 trigger tree");
    assert_eq!(script.entry, 0);
    assert_eq!(script.player_triggers, vec![(3, 2)], "player 3's chain");
    assert!(script.get(2).is_some(), "the player chain is a real node");

    let world = mpd3
        .to_map_world(1, Difficulty::Normal)
        .expect("mpd3 world");
    assert_eq!(world.group_cap, 8, "variable 223's shipped ceiling");
}

/// Every shipped map's entry word and player trigger words resolve to real
/// condition nodes. The tick has no other way to start a chain: the only
/// callers of `FUN_0050c000` are its own entry call (`0x4ff3d7`) and the
/// 24-slot loop (`0x4ff3f4`), so a map that named a missing id would never
/// run that part of its script.
#[test]
fn every_shipped_map_names_chains_that_exist() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut maps = 0;
    let mut entries = 0;
    let mut player_chains = 0;
    for name in freedkii_level::map_names(&dir) {
        let level = load_named(&dir, &name).unwrap_or_else(|error| panic!("{name}: {error}"));
        let Some(script) = level.script() else {
            continue;
        };
        maps += 1;
        if script.entry != 0 {
            let node = script
                .get(script.entry)
                .unwrap_or_else(|| panic!("{name}: entry {} names no node", script.entry));
            assert!(
                node.is_condition(),
                "{name}: entry {} is not a condition",
                script.entry
            );
            entries += 1;
        }
        for &(player, id) in &script.player_triggers {
            let node = script
                .get(id)
                .unwrap_or_else(|| panic!("{name}: player trigger {id} names no node"));
            assert!(
                node.is_condition(),
                "{name}: player {player} trigger {id} is not a condition"
            );
            player_chains += 1;
        }
    }
    assert!(maps >= 45, "only {maps} maps carried a trigger tree");
    assert!(entries > 0 && player_chains > 0);
    eprintln!("{maps} maps: {entries} entries, {player_chains} player chains");
}

/// `GlobalVariables.kwd`'s id-65 cells are real curves, and the loader must
/// hand them to the world (and to every creature it places).
#[test]
fn shipped_level_curves_drive_the_world() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let loaded = load(&dir, 0).expect("level 1");
    let curves = loaded.level_curves();
    assert_eq!(curves.health_percent(10), 600, "health row 1 at level 10");
    assert_eq!(curves.damage_percent(10), 250, "damage row 5 at level 10");
    // Rows 2 and 3 are the fear threshold and threat share the panic check
    // and the threat broadcast read. They share one shipped ladder,
    // 125 % through 500 %.
    assert_eq!(curves.fear_percent(2), 125, "fear row 2 at level 2");
    assert_eq!(curves.fear_percent(10), 500, "fear row 2 at level 10");
    assert_eq!(curves.threat_percent(2), 125, "threat row 3 at level 2");
    assert_eq!(curves.threat_percent(10), 500, "threat row 3 at level 10");
    assert_eq!(curves.experience_percent(2), 130, "experience row 13");
    assert_eq!(curves.research_percent(2), 125, "research row 17");
    assert_eq!(
        curves.research_percent(10),
        700,
        "research row 17 at level 10"
    );
    assert_eq!(curves.xp_to_next_level(2), 3900);

    // Row 10 scales each creature's mana contribution (definition `+0x6a2`,
    // per-creature tick `0x476600`). It is 100 % everywhere but level 4,
    // where the shipped cell is 25 %.
    assert_eq!(curves.mana_percent(2), 100, "mana row 10");
    assert_eq!(curves.mana_percent(4), 25, "mana row 10 at level 4");
    assert_eq!(curves.mana_percent(10), 100, "mana row 10 at level 10");

    // Row 18 scales the manufacturing rate at the workshop tick `0x475e50`
    // and repeats the research curve; the port reads it into
    // `LevelCurves::manufacturing_percent`. Row 16 scales the training rate at
    // `0x475f90` and holds 100 everywhere, which is why the guide prints one
    // EPs/sec per creature, so it needs no curve of its own.
    let stats = &loaded
        .variables
        .as_ref()
        .expect("variables table")
        .creature_stats;
    let curve = |stat: i32| -> Vec<(i32, i32)> {
        let mut cells: Vec<(i32, i32)> = stats
            .iter()
            .filter(|cell| cell.stat == stat)
            .map(|cell| (cell.level, cell.value))
            .collect();
        cells.sort_unstable();
        cells
    };
    assert_eq!(
        curve(10),
        vec![
            (2, 100),
            (3, 100),
            (4, 25),
            (5, 100),
            (6, 100),
            (7, 100),
            (8, 100),
            (9, 100),
            (10, 100)
        ],
        "mana contribution row 10"
    );
    assert_eq!(
        curve(18),
        vec![
            (2, 125),
            (3, 175),
            (4, 250),
            (5, 300),
            (6, 350),
            (7, 400),
            (8, 450),
            (9, 550),
            (10, 700)
        ],
        "manufacturing row 18"
    );
    assert_eq!(
        curve(16),
        vec![
            (2, 100),
            (3, 100),
            (4, 100),
            (5, 100),
            (6, 100),
            (7, 100),
            (8, 100),
            (9, 100),
            (10, 100)
        ],
        "training row 16"
    );
    let world = loaded
        .to_world(0, 1, Difficulty::Normal)
        .expect("build the world");
    assert_eq!(world.curves, curves);
    assert_eq!(
        world.training_max_level, 4,
        "variable 126's shipped cap reaches the world"
    );
    for creature in &world.creatures {
        assert_eq!(creature.curves, curves, "placed creatures carry the curves");
    }
}

/// The creature tick reads two scalar variables: the percentage a converted
/// creature adds and the cap on a player's mana income. Both sit in the
/// shipped globals, and no level table overrides either.
#[test]
fn shipped_mana_variables_are_the_ones_the_tick_reads() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let loaded = load(&dir, 0).expect("level 1");
    let variables = loaded.variables.as_ref().expect("variables table");
    assert_eq!(
        variables.value(112),
        Some(0),
        "the converted-creature bonus is off"
    );
    assert_eq!(variables.value(235), Some(500), "500 is the income cap");

    let mut tables = 0;
    for entry in std::fs::read_dir(&dir).expect("read maps").flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.ends_with("variables.kld") {
            continue;
        }
        let bytes = std::fs::read(entry.path()).expect("read variables");
        let table = freedkii_level::VariablesFile::parse(&bytes).expect("parse variables");
        assert_eq!(table.value(112), None, "{name} overrides 112");
        assert_eq!(table.value(235), None, "{name} overrides 235");
        tables += 1;
    }
    assert!(tables > 0, "the maps directory ships level tables");
}

/// The `Increase Gold` and `Mana Boost` specials read two shipped globals:
/// 27 is the gold budget (10000) and 28 the mana the boost adds (50000). No
/// level table overrides either, so the core's constants are the values the
/// game runs with.
#[test]
fn shipped_special_object_variables_are_the_ones_the_handlers_read() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let loaded = load(&dir, 0).expect("level 1");
    let variables = loaded.variables.as_ref().expect("variables table");
    assert_eq!(variables.value(24), Some(3000), "gold a treasury tile takes");
    assert_eq!(variables.value(27), Some(10000), "the Increase Gold budget");
    assert_eq!(variables.value(28), Some(50000), "the Mana Boost amount");
    assert_eq!(variables.value(188), Some(10), "imps a Receive Imps adds");

    let mut tables = 0;
    let mut gold_overrides = 0;
    for entry in std::fs::read_dir(&dir).expect("read maps").flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.ends_with("variables.kld") {
            continue;
        }
        let bytes = std::fs::read(entry.path()).expect("read variables");
        let table = freedkii_level::VariablesFile::parse(&bytes).expect("parse variables");
        assert_eq!(table.value(24), None, "{name} overrides 24");
        if let Some(budget) = table.value(27) {
            assert_eq!(budget, 50_000, "{name} raises the gold budget");
            assert!(name.starts_with("level17"), "only Level17 raises it: {name}");
            gold_overrides += 1;
        }
        assert_eq!(table.value(28), None, "{name} overrides 28");
        assert_eq!(table.value(188), None, "{name} overrides 188");
        tables += 1;
    }
    assert!(tables > 0, "the maps directory ships level tables");
    assert_eq!(gold_overrides, 1, "exactly one level raises the gold budget");
}

/// The training room's two rules are shipped globals as well: 126 caps the
/// room at level 4 and 179 pays 8 experience a tick. No level table overrides
/// either, so the core's constants are the values the game runs with.
#[test]
fn shipped_training_variables_are_the_ones_the_tick_reads() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let loaded = load(&dir, 0).expect("level 1");
    let variables = loaded.variables.as_ref().expect("variables table");
    assert_eq!(variables.value(126), Some(4), "the training cap");
    assert_eq!(
        variables.value(179),
        Some(8),
        "experience a training tick pays"
    );

    let mut tables = 0;
    for entry in std::fs::read_dir(&dir).expect("read maps").flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.ends_with("variables.kld") {
            continue;
        }
        let bytes = std::fs::read(entry.path()).expect("read variables");
        let table = freedkii_level::VariablesFile::parse(&bytes).expect("parse variables");
        assert_eq!(table.value(126), None, "{name} overrides 126");
        assert_eq!(table.value(179), None, "{name} overrides 179");
        tables += 1;
    }
    assert!(tables > 0, "the maps directory ships level tables");
}

#[test]
fn every_shipped_terrain_map_parses() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut parsed = 0;
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&dir)
        .expect("read maps directory")
        .flatten()
    {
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
fn authored_mana_vaults_keep_their_own_tile() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut vaults = 0u32;
    let mut claimed = 0u32;
    for entry in std::fs::read_dir(&dir)
        .expect("read maps directory")
        .flatten()
    {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !name.to_ascii_lowercase().ends_with("map.kld") {
            continue;
        }
        let bytes = std::fs::read(&path).expect("read map");
        let map = LevelMap::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        for tile in map.tiles() {
            if tile.terrain == 31 || tile.terrain == 32 {
                vaults += 1;
                assert_eq!(
                    freedkii_core::tile_for(tile.terrain),
                    Tile::ManaVault,
                    "{name}: vault terrain {} folded into another tile",
                    tile.terrain
                );
                if tile.terrain == 32 {
                    claimed += 1;
                    assert_ne!(tile.flags, 2, "{name}: a claimed vault has no owner");
                }
            }
        }
    }
    // The shipped maps place 182 reservoir tiles between them; 129 are
    // authored as already claimed by a player and supply mana.
    assert_eq!(vaults, 182, "shipped mana vault tiles");
    assert_eq!(claimed, 129, "shipped claimed vault tiles");
}

#[test]
fn campaign_briefings_decode_the_authored_titles() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    for level in 0..20u32 {
        let loaded = load(&dir, level).unwrap_or_else(|e| panic!("level {}: {e}", level + 1));
        let briefing = loaded
            .briefing
            .unwrap_or_else(|| panic!("level {} has no LEVELn_BRIEFING.str", level + 1));
        // The table opens with the level title and the realm it sits in.
        let title = briefing
            .strings
            .first()
            .map(|line| line.trim())
            .unwrap_or("");
        let realm = briefing
            .strings
            .get(1)
            .map(|line| line.trim())
            .unwrap_or("");
        assert!(
            !title.is_empty(),
            "level {} has no briefing title",
            level + 1
        );
        assert!(
            !realm.is_empty(),
            "level {} has no briefing realm",
            level + 1
        );
    }
    let first = load(&dir, 0)
        .expect("level 1")
        .briefing
        .expect("LEVEL1_BRIEFING.str");
    assert_eq!(first.get(0), Some("Warcry"));
    assert_eq!(first.get(1), Some("Smilesville"));
    assert!(
        first.get(2).map(|line| line.contains("Lord Antonius")) == Some(true),
        "level 1's first objective is the authored one: {:?}",
        first.get(2)
    );
    let last = load(&dir, 19)
        .expect("level 20")
        .briefing
        .expect("LEVEL20_BRIEFING.str");
    assert_eq!(last.get(0), Some("Regicide"));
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
            "level {}: rock walls the hero gate off from the heart",
            level + 1
        );
    }
}

#[test]
fn retail_levels_bring_their_own_starting_state() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    // Level 1 is the tutorial: four imps, an empty treasury, nobody hostile.
    let first = load(&dir, 0).expect("level 1");
    let scenario = first.scenario();
    assert_eq!(scenario.starting_gold, Some(0), "level 1 starting gold");
    assert_eq!(scenario.starting_mana, Some(100), "level 1 starting mana");
    assert_eq!(scenario.creatures.len(), 4, "level 1 starting creatures");
    assert!(
        scenario
            .creatures
            .iter()
            .all(|creature| creature.kind == CreatureKind::Imp),
        "level 1 should start with imps only"
    );
    let world = first
        .to_world(0, 7, Difficulty::Normal)
        .expect("level 1 world");
    assert_eq!(world.gold, 0);
    assert_eq!(world.creatures.len(), 4);
    assert!(world.creatures.iter().all(|c| c.kind == CreatureKind::Imp));
    // Level 1 overrides the global ten-minute payday with twenty minutes, and
    // the global mana bar is the original's 200000.
    assert_eq!(world.payday_interval(), 1200 * 12);
    assert_eq!(world.mana_max(), 200_000);
    let variables = first.variables.as_ref().expect("level 1 variables");
    assert_eq!(
        variables.value(freedkii_level::variables::id::CLAIM_TILE_HEALTH),
        Some(825),
        "the global table should merge under the level table"
    );
    // The dig chain ships beside the claim cost: mine -300, dig -5000,
    // own-side -130, enemy-side -8. Level 1 overrides none of them.
    assert_eq!(
        variables.value(freedkii_level::variables::id::MINE_GOLD_HEALTH),
        Some(-300),
        "mine power should ride the global table"
    );
    assert_eq!(
        variables.value(freedkii_level::variables::id::DIG_ROCK_HEALTH),
        Some(-5000),
        "dig power should ride the global table"
    );
    assert_eq!(
        variables.value(freedkii_level::variables::id::DIG_OWN_TILE_HEALTH),
        Some(-130),
        "own-side dig power should ride the global table"
    );
    assert_eq!(
        variables.value(freedkii_level::variables::id::DIG_ENEMY_TILE_HEALTH),
        Some(-8),
        "enemy-side dig power should ride the global table"
    );

    // Level 2 hands the Keeper a full treasury, exactly as the level file says.
    let second = load(&dir, 1).expect("level 2");
    let second = second.scenario();
    assert_eq!(second.starting_gold, Some(16_000));
    assert_eq!(second.starting_mana, Some(0));

    let mut placed_creatures = 0usize;
    let mut placed_heroes = 0usize;
    let mut loose_gold = 0usize;
    let mut loose_gold_amount = 0u32;
    let mut loose_crates = 0usize;
    let mut loose_gems = 0usize;
    let mut authored_gem_tiles = Vec::new();
    let mut hero_purses = 0u32;
    let mut party_purses = 0u32;
    for level in 0..20u32 {
        let loaded = load(&dir, level).unwrap_or_else(|e| panic!("level {}: {e}", level + 1));
        assert!(
            loaded.things.is_some(),
            "level {} ships no Things layer",
            level + 1
        );
        assert!(
            loaded.players.is_some(),
            "level {} ships no Players layer",
            level + 1
        );
        let triggers = loaded.triggers.as_ref().expect("triggers layer");
        assert!(
            !triggers.roots().is_empty(),
            "level {} has no trigger roots",
            level + 1
        );
        let parties = triggers.hero_parties().count();
        if level == 4 {
            assert_eq!(parties, 15, "level 5 ships fifteen hero parties");
        }
        let variables = loaded.variables.as_ref().expect("merged variables");
        assert!(
            variables
                .value(freedkii_level::variables::id::CLAIM_TILE_HEALTH)
                .is_some(),
            "level {} has no global variables",
            level + 1
        );
        let scenario = loaded.scenario();
        placed_creatures += scenario.creatures.len();
        placed_heroes += scenario.heroes.len();
        loose_gold += scenario.gold_piles.len();
        loose_gold_amount += scenario
            .gold_piles
            .iter()
            .map(|pile| pile.amount)
            .sum::<u32>();
        loose_crates += scenario.crates.len();
        loose_gems += scenario.portal_gems.len();
        authored_gem_tiles.extend(scenario.portal_gems.iter().map(|gem| gem.at));
        assert!(
            scenario.portal_gems.iter().all(|gem| gem.owner == 1),
            "level {} authors a Gem for a player other than Good Player 1",
            level + 1
        );
        hero_purses += scenario.heroes.iter().map(|hero| hero.gold).sum::<u32>();
        if let Some(script) = loaded.script() {
            for party in script.parties.values() {
                party_purses += party.iter().map(|member| member.gold).sum::<u32>();
            }
        }
        if level == 5 {
            assert_eq!(
                scenario.crates.len(),
                11,
                "level 6a ships 11 trap and door crates"
            );
        }
        if level == 15 {
            assert_eq!(
                scenario.crates.len(),
                9,
                "level 16 ships 9 secret-door crates"
            );
        }
        if level == 15 {
            assert_eq!(
                scenario.gold_piles.len(),
                21,
                "level 16 ships 21 loose gold piles"
            );
        }
        if level == 19 {
            assert_eq!(scenario.gold_piles.len(), 3, "level 20 ships 3 loose piles");
            assert_eq!(
                scenario
                    .gold_piles
                    .iter()
                    .map(|pile| pile.amount)
                    .sum::<u32>(),
                15_000,
                "level 20's loose gold totals the author's 15000"
            );
        }
        let mut world = loaded
            .to_world(level, 1, Difficulty::Normal)
            .unwrap_or_else(|e| panic!("level {}: {e}", level + 1));
        // Level 18's Things layer genuinely places no imp: the human keeps
        // two Mistresses. The original supplies workers through its free-imp
        // rule, so the level gains one within the shipped five seconds.
        if !world.creatures.iter().any(|c| c.kind == CreatureKind::Imp) {
            for _ in 0..5 * freedkii_core::TICKS_PER_SECOND {
                world.step();
            }
        }
        assert!(
            world.creatures.iter().any(|c| c.kind == CreatureKind::Imp),
            "level {} never receives a worker",
            level + 1
        );
        for creature in &world.creatures {
            assert!(
                world.grid.get(creature.at.0, creature.at.1).is_some(),
                "level {}: creature at {:?} is outside the map",
                level + 1,
                creature.at
            );
            assert!(
                1 <= creature.level() && creature.level() <= freedkii_core::MAX_LEVEL,
                "level {}: creature level {}",
                level + 1,
                creature.level()
            );
        }
    }
    assert!(
        placed_creatures > 100,
        "the campaign should place many creatures, got {placed_creatures}"
    );
    assert!(
        placed_heroes > 50,
        "the campaign should place many heroes, got {placed_heroes}"
    );
    // This loop plays each realm's first map. Realm 6's second map
    // (`Level6b`) authors four more piles worth 3102 gold.
    assert_eq!(
        loose_gold, 77,
        "the first map of every realm places 77 loose gold piles"
    );
    assert_eq!(
        loose_gold_amount, 43_700,
        "those piles' money fields total 43700 gold"
    );
    // The crates need only their `Objects.kwd` name: level 6a's eleven are
    // fear, sentry and barricade crates, and level 16's nine are secret doors.
    assert_eq!(
        loose_crates, 49,
        "the first map of every realm places 49 trap and door crates"
    );
    assert_eq!(
        loose_gems, 3,
        "level 18, 19 and 20 each author one loose Portal Gem"
    );
    // Action 2 makes the others while the level runs; the authored rows are
    // all `Objects.kwd` 28 for the Good Player.
    assert!(
        authored_gem_tiles == vec![(47, 53), (61, 41), (49, 5)],
        "authored Gem tiles moved: {authored_gem_tiles:?}"
    );
    // The manual's Hero Bounty: heroes "carry far more cash on them". These
    // are the `Things.kld` gold fields: 4393 on the good-creature records and
    // 7797 on the hero-party members. Parties are staged separately and arrive
    // from a trigger, so their purses are added below rather than to this.
    assert_eq!(
        hero_purses, 4_393,
        "the first maps' placed heroes carry 4393 good gold"
    );
    assert_eq!(
        party_purses, 7_797,
        "their hero party members carry 7797 gold"
    );
}

/// Flood fill the way a hero walks.
/// Whether the gate and heart are on one patch of walkable map.
///
/// [`LevelMap::layout`] opens a corridor between them because FreeDKII's
/// heroes can neither dig nor build bridges; this check guards that corridor.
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
            let open = world
                .grid
                .get(nx, ny)
                .is_some_and(freedkii_core::Tile::is_walkable_by_hero);
            if open {
                seen[index] = true;
                queue.push_back((nx, ny));
            }
        }
    }
    false
}

#[test]
fn shipped_text_decodes_and_level_one_runs_its_script() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let loaded = load(&dir, 0).expect("level 1");
    let strings = loaded
        .strings
        .as_ref()
        .expect("Data/Text/Default/LEVEL1.str");
    assert!(
        strings.get(0).unwrap_or("").contains("Lord Antonius"),
        "first level string should name the guardian, got {:?}",
        strings.get(0)
    );
    assert!(
        strings
            .get(4)
            .unwrap_or("")
            .to_ascii_lowercase()
            .contains("gold"),
        "the fifth level string should mention gold, got {:?}",
        strings.get(4)
    );
    let speeches = loaded.speeches.as_ref().expect("Speech.str");
    assert!(
        speeches.len() > 500,
        "speech table has {} strings",
        speeches.len()
    );

    let mut world = loaded
        .to_world(0, 1, Difficulty::Normal)
        .expect("level 1 world");
    assert!(world.has_script(), "level 1 ships Triggers.kld");
    let script = world.script.as_ref().unwrap();
    assert!(
        script.nodes.len() > 300,
        "level 1 script has {} nodes",
        script.nodes.len()
    );
    assert!(
        !script.action_points.is_empty(),
        "level 1 ships action points in Things.kld"
    );
    let bank = script
        .speech_bank
        .clone()
        .expect("level 1 ships a speech bank");

    for _ in 0..36 {
        world.step();
    }
    assert!(
        world
            .log
            .iter()
            .any(|line| line.contains("Dungeon Heart") || line.contains("Observe")),
        "the opening tutorial line should be decoded, log: {:?}",
        world.log
    );
    assert!(
        !world.script_state.speeches.is_empty(),
        "the script queues speech ids for the front end"
    );
    assert!(
        world.script_state.speeches.iter().all(|id| *id < 1200),
        "level speech ids address the level's own lines"
    );
    assert!(
        bank.to_string_lossy().contains("speech_level1"),
        "speech bank should be the level 1 bank, got {}",
        bank.display()
    );
    assert!(bank.is_file(), "{} is missing", bank.display());
    let tail = &world.log[world.log.len().saturating_sub(4)..];
    eprintln!("log tail after 3s: {tail:?}");
}

#[test]
fn carrying_into_a_later_level_keeps_its_retail_script() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let first = load(&dir, 0).expect("level 1");
    let second = load(&dir, 1).expect("level 2");
    let first = first
        .to_world(0, 1, Difficulty::Normal)
        .expect("level 1 world");
    let second = second
        .to_world(1, 1, Difficulty::Normal)
        .expect("level 2 world");
    assert!(second.has_script(), "level 2 ships Triggers.kld");
    let carried = first.carry_into(second);
    assert_eq!(carried.level, 1);
    assert!(
        carried.has_script(),
        "carrying the army must not drop the new level's script"
    );
}

#[test]
fn split_realms_keep_every_map_part() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    // Realm 6 is two missions, realm 11 is three; each map is played.
    let six = freedkii_level::parts(&dir, 5);
    assert_eq!(six.len(), 2, "level 6 ships 6a and 6b");
    assert!(six[0]
        .to_str()
        .unwrap()
        .to_ascii_lowercase()
        .ends_with("level6amap.kld"));
    assert!(six[1]
        .to_str()
        .unwrap()
        .to_ascii_lowercase()
        .ends_with("level6bmap.kld"));
    assert_eq!(
        freedkii_level::part_count(&dir, 10),
        3,
        "level 11 ships 11a-c"
    );
    let second = freedkii_level::load_part(&dir, 5, 1).expect("level 6b");
    assert_eq!(second.code().as_deref(), Some("6b"));
    assert_eq!(second.part, 1);
    let world = second
        .to_world(5, 1, Difficulty::Normal)
        .expect("level 6b world");
    assert_eq!(world.map_part, 1, "the world knows which map it is playing");
}

#[test]
fn the_levels_own_doors_are_staged_in_the_world() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    // Level 6a's author gives the Keeper six wooden doors and three
    // barricades; every shipped door row is modelled.
    let loaded = load(&dir, 5).expect("level 6a");
    let world = loaded
        .to_world(5, 1, Difficulty::Normal)
        .expect("level 6a world");
    let keepers: Vec<_> = world.doors.iter().filter(|door| door.owner == 3).collect();
    assert_eq!(
        keepers.len(),
        9,
        "the Keeper's six doors and three barricades stand"
    );
    assert_eq!(
        keepers
            .iter()
            .filter(|door| door.kind == DoorKind::Wooden)
            .count(),
        6,
        "the Keeper's authored doors are wooden"
    );
    assert_eq!(
        keepers
            .iter()
            .filter(|door| door.kind == DoorKind::Barricade)
            .count(),
        3,
        "the Keeper's authored barricades stand"
    );
    for door in &world.doors {
        assert_eq!(
            world.grid.get(door.at.0, door.at.1),
            Some(Tile::Door),
            "a staged door stands on its own tile"
        );
    }
}

#[test]
fn the_other_players_doors_and_traps_are_staged_with_their_owner() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut others = 0;
    let mut heroes = 0;
    for level in 0..freedkii_core::CAMPAIGN_LEVELS {
        for part in 0..freedkii_level::part_count(&dir, level) {
            let Ok(loaded) = freedkii_level::load_part(&dir, level, part) else {
                continue;
            };
            let Ok(world) = loaded.to_world(level, 1, Difficulty::Normal) else {
                continue;
            };
            for door in &world.doors {
                if door.owner == 3 {
                    continue;
                }
                others += 1;
                if door.owner == freedkii_core::GOOD_PLAYER {
                    heroes += 1;
                }
                assert!(
                    DoorKind::ALL_ROWS.contains(&door.kind),
                    "every staged door is a modelled kind"
                );
            }
            for trap in &world.traps {
                if trap.owner != 3 {
                    others += 1;
                    assert!(trap.charges >= 1, "a staged trap keeps its charges");
                }
            }
        }
    }
    assert!(others > 0, "the maps author defences for other players");
    assert!(heroes > 0, "the good player's doors are among them");
}

#[test]
fn action_points_run_their_own_trigger_chains() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let loaded = load(&dir, 0).expect("load level 1");
    let script = loaded.script().expect("level 1 ships a trigger tree");
    assert_eq!(script.human_player, 3, "the campaign's player is id 3");
    let area = |id: u8| {
        script
            .action_points
            .get(&id)
            .map(|(start, end)| ((end.0 - start.0).abs() + 1) * ((end.1 - start.1).abs() + 1))
    };
    // The two authored points level 1's script counts tiles in.
    assert_eq!(area(20), Some(15));
    assert_eq!(area(21), Some(9));
    for (id, trigger) in &script.action_point_triggers {
        assert!(
            script.get(*trigger).is_some(),
            "action point {id} names missing trigger {trigger}"
        );
        assert!(
            script.action_point_nodes.contains(trigger),
            "action point {id}'s chain is part of its own walk"
        );
    }
    // The map's owner byte reaches the grid: AP 20's three reinforced-wall
    // tiles are player 3's, and its twelve rock tiles are neutral.
    let grid = loaded.map.to_grid();
    let owned = (26..=30)
        .flat_map(|y| (8..=10).map(move |x| (x, y)))
        .filter(|&(x, y)| grid.owner(x, y) == 3)
        .count();
    assert_eq!(owned, 3, "AP 20's reinforced wall is player 3's");
    let walls = (26..=30)
        .flat_map(|y| (8..=10).map(move |x| (x, y)))
        .filter(|&(x, y)| grid.terrain_code(x, y) == 9)
        .count();
    assert_eq!(walls, 3, "AP 20 keeps its Reinforced Wall code 9");

    // AP 20 is the tutorial's cave: tag less than all 15 tiles, then require
    // all 15 to be the Keeper's, while watching for a Hatchery on them.
    let mut chain = Vec::new();
    let mut stack = vec![script.action_point_triggers[&20]];
    while let Some(id) = stack.pop() {
        let Some(node) = script.get(id) else { break };
        if chain.contains(&id) {
            continue;
        }
        chain.push(id);
        stack.extend([node.next, node.child].into_iter().filter(|id| *id != 0));
    }
    let kinds: Vec<(u8, [u8; 8])> = chain
        .iter()
        .filter_map(|id| script.get(*id))
        .map(|node| (node.kind, node.params))
        .collect();
    assert!(
        kinds
            .iter()
            .any(|(kind, params)| *kind == 41 && params[1] == 3),
        "AP 20 requires its 15 tiles for player 3: {kinds:?}"
    );
    assert!(
        kinds
            .iter()
            .any(|(kind, params)| *kind == 42 && params[1] == 3 && params[2] == 13),
        "AP 20 watches for a Hatchery (terrain 13): {kinds:?}"
    );
    assert!(
        kinds
            .iter()
            .any(|(kind, params)| *kind == 62 && params[1] == 3),
        "AP 20 counts its own tagged tiles: {kinds:?}"
    );
}

#[test]
fn the_shipped_high_score_table_reads_as_ten_rows() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let Some(path) = freedkii_level::hiscores_path(&dir) else {
        eprintln!("skipping: the install ships no Settings/HiScores.dat");
        return;
    };
    let bytes = std::fs::read(&path).expect("read HiScores.dat");
    let rows = freedkii_core::hiscores::parse(&bytes);
    assert_eq!(rows.len(), 10, "the shipped table holds ten rows");
    assert!(
        rows.windows(2).all(|pair| pair[0].score >= pair[1].score),
        "rows run from the highest score down"
    );
    assert_eq!(rows[0].score, 1_000_000);
    assert_eq!(rows[0].name, "Alex Peters");
    assert_eq!(rows[0].level, "20");
    // The lettered maps are recorded as `11c` and `6a`, not `11` and `6`.
    let codes: Vec<&str> = rows.iter().map(|row| row.level.as_str()).collect();
    assert!(codes.contains(&"11c"), "codes were {codes:?}");
    assert!(codes.contains(&"6a"), "codes were {codes:?}");
    // Ten fixed 76-byte records, so re-encoding the rows reproduces the file.
    assert_eq!(
        bytes.len(),
        freedkii_core::hiscores::SLOTS * freedkii_core::hiscores::RECORD
    );
    assert_eq!(freedkii_core::hiscores::encode(&rows), bytes);
}

#[test]
fn the_players_room_list_holds_only_its_own_rooms() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    // Level 1 authors one heart room for player 3 and no other room; its
    // portal is the Neutral Player's until the Keeper claims it.
    let world = load(&dir, 0)
        .expect("level 1")
        .to_world(0, 1, Difficulty::Normal)
        .expect("level 1 world");
    let rooms = world.room_list();
    let kinds: Vec<u8> = rooms.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(kinds, vec![5], "level 1's heart is its only room");
    assert_eq!(
        rooms[0].1.len(),
        25,
        "the authored heart room is the 5x5 heart"
    );

    // Level 3 authors a Treasury for the Good Player (owner 1) and level 8 a
    // Casino for the Neutral Player (owner 2). Neither is the human's.
    for (level, kind) in [(2u32, 1u8), (7, 15)] {
        let world = load(&dir, level)
            .unwrap_or_else(|e| panic!("level {}: {e}", level + 1))
            .to_world(level, 1, Difficulty::Normal)
            .unwrap_or_else(|e| panic!("level {}: {e}", level + 1));
        assert!(
            !world.room_list().iter().any(|(record, _)| *record == kind),
            "level {}'s authored room of kind {kind} belongs to another player",
            level + 1
        );
    }
}

#[test]
fn create_creature_records_name_a_creature_and_its_player() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    // `FUN_0050c980` case 1 reads a `Creatures.kwd` id from `params[0]`, the
    // player's record from `params[1]`, a starting level from `params[2]` and
    // the tile from `params[4..7]`. Level 15 raises the Good Player's garrison
    // with it, so its ids are heroes the Keeper table does not name.
    let loaded = load(&dir, 14).expect("level 15");
    let script = loaded.script().expect("level 15 ships a trigger tree");
    let players = loaded.players.as_ref().expect("level 15 has players");
    let grid = loaded.map.to_grid();
    let mut seen = 0;
    for node in script
        .nodes
        .values()
        .filter(|node| node.tag == 214 && node.kind == 1)
    {
        seen += 1;
        let creature = node.param_u8(0);
        assert!(
            freedkii_level::keeper_creature(creature).is_some()
                || freedkii_level::hero_kind(creature).is_some(),
            "params[0] {creature} names a Creatures.kwd record: {:?}",
            node.params
        );
        let player = node.param_u8(1);
        assert!(
            players
                .players
                .iter()
                .any(|record| record.id as u8 == player),
            "params[1] {player} is a player, not the creature: {:?}",
            node.params
        );
        let (x, y) = (node.param_u16(4) as i32, node.param_u16(6) as i32);
        assert!(
            grid.get(x, y).is_some(),
            "the authored tile ({x}, {y}) is on the map"
        );
    }
    assert!(seen >= 10, "level 15 raises a garrison: {seen} records");
}

#[test]
fn availability_rows_open_the_menu_each_level_teaches() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let world = |level: u32| {
        load(&dir, level)
            .unwrap_or_else(|e| panic!("level {}: {e}", level + 1))
            .to_world(level, 1, Difficulty::Normal)
            .unwrap_or_else(|e| panic!("level {}: {e}", level + 1))
    };

    // The global table's base rows (player 0) open Treasury, Lair, Portal,
    // Hatchery and Library; level 1's own rows then hide the Treasury and the
    // Library and lock the Portal. Its script only ever teaches a Lair ("Your
    // Goblins need a Lair") and a Hatchery, and its only granted creature is
    // the Goblin.
    let first = world(0);
    assert_eq!(
        first.available_rooms,
        vec![RoomKind::Lair, RoomKind::Hatchery],
        "level 1 leaves the Lair and the Hatchery"
    );
    assert_eq!(
        first.available_creatures,
        vec![CreatureKind::Goblin],
        "level 1 brings only Goblins"
    );
    // Its `CREATURE_POOL` row is fifteen Goblins, the portal's whole roster.
    let roster = first
        .portal_roster
        .as_ref()
        .expect("level 1 carries a creature pool");
    assert_eq!(roster.len(), 15, "level 1's pool is fifteen creatures");
    assert!(
        roster.iter().all(|kind| *kind == CreatureKind::Goblin),
        "level 1's pool is all Goblins"
    );

    // Level 5's rows add the Warlock, Dark Elf, Goblin, Troll and the hero
    // Fairy, whose id has no Keeper creature, so the Troll keeps five.
    let fifth = world(4);
    let roster = fifth
        .portal_roster
        .as_ref()
        .expect("level 5 carries a creature pool");
    assert_eq!(
        roster.iter().filter(|kind| **kind == CreatureKind::Troll).count(),
        5,
        "level 5 pools five Trolls"
    );
    // The global rows leave traps, doors and spells researchable and level
    // 1's own rows hide them, so the workshop and the spell book start empty.
    assert!(first.available_traps.is_empty(), "level 1 offers no traps");
    assert!(first.available_doors.is_empty(), "level 1 offers no doors");
    assert!(
        first.available_spells.is_empty(),
        "level 1 offers no spells"
    );

    // Level 2 adds the Training Room and keeps the base Lair, while its own
    // row still hides the Treasury.
    let second = world(1);
    assert!(second.available_rooms.contains(&RoomKind::TrainingRoom));
    assert!(!second.available_rooms.contains(&RoomKind::Treasury));
    assert!(second.available_creatures.contains(&CreatureKind::Warlock));

    // Level 8 grants the Casino and the Torture Chamber on top of the base
    // set, so the Treasury it never mentions stays buildable there.
    let eighth = world(7);
    assert!(eighth.available_rooms.contains(&RoomKind::Casino));
    assert!(eighth.available_rooms.contains(&RoomKind::TortureChamber));
    assert!(eighth.available_rooms.contains(&RoomKind::Treasury));
    assert!(eighth.available_creatures.contains(&CreatureKind::Mistress));
    assert!(
        !eighth.available_traps.is_empty(),
        "level 8 opens some of its traps"
    );
    assert!(
        !eighth.available_spells.is_empty(),
        "level 8 opens some of its spells"
    );
}

#[test]
fn the_library_orders_only_what_the_realm_marks_researchable() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let world = |level: u32| {
        load(&dir, level)
            .unwrap_or_else(|e| panic!("level {}: {e}", level + 1))
            .to_world(level, 1, Difficulty::Normal)
            .unwrap_or_else(|e| panic!("level {}: {e}", level + 1))
    };

    // Level 1's own rows hide every spell, so its library has nothing on the
    // order even though the global table marks twelve of them researchable.
    assert!(
        world(0).research_order.is_empty(),
        "level 1 has no library research"
    );

    // Level 2 leaves spells 4 and 6 researchable. Record 4 is Create Imp and
    // record 6 Thunderbolt, both modelled now, so the library studies them in
    // the order the level lists them, both at the shipped 1000.
    assert_eq!(
        world(1).research_order,
        vec![
            ResearchStep {
                target: ResearchTarget::Spell(Spell::CreateImp),
                points: 1000,
            },
            ResearchStep {
                target: ResearchTarget::Spell(Spell::Thunderbolt),
                points: 1000,
            },
        ],
        "level 2's library researches Create Imp then Thunderbolt"
    );
}

#[test]
fn the_temple_ships_the_realms_sacrifice_recipes() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let world = load(&dir, 0)
        .unwrap()
        .to_world(0, 1, Difficulty::Normal)
        .unwrap();

    assert_eq!(
        world.sacrifices.len(),
        16,
        "the global table ships sixteen recipes"
    );
    // Two Vampires grant a Bile Demon (Creatures.kwd record 3).
    let gift = world
        .sacrifices
        .iter()
        .find(|recipe| {
            recipe.item_count() == 2
                && recipe
                    .items
                    .iter()
                    .filter(|item| item.creature_kind() == Some(CreatureKind::Vampire))
                    .count()
                    == 2
        })
        .expect("the table's two-Vampire recipe");
    assert_eq!(gift.reward_creature(), Some(CreatureKind::BileDemon));

    // Five of the sixteen grant an Objects.kwd special, and all five name a
    // special whose effect this port implements.
    assert!(world
        .sacrifices
        .iter()
        .any(|recipe| recipe.reward == 2 && recipe.reward_id == 122));
    assert_eq!(
        world
            .sacrifices
            .iter()
            .filter(|recipe| recipe.reward == 2)
            .count(),
        5,
        "five recipes grant a Special [ ... ] object"
    );
    assert!(world
        .sacrifices
        .iter()
        .any(|recipe| recipe.reward_object() == Some(TempleReward::ManaBoost)));
    // All five object recipes are payable now that captured heroes fill their
    // slots: both Receive Imps recipes ask for Keeper creatures, Mana Boost
    // asks for three Monks, Make Safe for two Dwarves and a Mistress, and
    // Reveal Map for a Firefly and a Knight, all of which this port models.
    assert_eq!(
        world
            .sacrifices
            .iter()
            .filter(|recipe| recipe.reward == 2 && SacrificeRecipe::is_playable(recipe))
            .count(),
        5
    );
    assert!(
        world
            .sacrifices
            .iter()
            .find(|recipe| recipe.reward_object() == Some(TempleReward::RevealMap))
            .expect("the Reveal Map recipe")
            .is_playable(),
        "Firefly and Knight are both modelled, so Reveal Map can be paid"
    );
}

#[test]
fn the_campaign_uses_exactly_these_action_kinds() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut used: std::collections::BTreeMap<u8, usize> = std::collections::BTreeMap::new();
    let mut files = 0;
    for entry in std::fs::read_dir(&dir)
        .expect("read maps directory")
        .flatten()
    {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.to_ascii_lowercase().ends_with("triggers.kld") {
            continue;
        }
        let bytes = std::fs::read(entry.path()).expect("read triggers");
        let triggers = TriggersFile::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        for node in triggers.nodes.values() {
            if node.is_action() {
                *used.entry(node.kind).or_insert(0) += 1;
            }
        }
        files += 1;
    }
    assert_eq!(files, 56, "every shipped map has a trigger file");

    // 38 kinds, in id order. The other thirteen of the table's 51 never
    // appear. `Create Portal Gem` is one of the eleven whose state the core
    // does not model; see `PORTING.md`.
    let kinds: Vec<u8> = used.keys().copied().collect();
    assert_eq!(
        kinds,
        vec![
            1, 2, 4, 6, 7, 8, 9, 10, 11, 14, 15, 16, 17, 18, 20, 21, 22, 23, 24, 26, 27, 28, 30,
            31, 32, 33, 34, 35, 37, 38, 42, 43, 44, 45, 47, 49, 50, 51
        ]
    );
    assert_eq!(
        used.values().sum::<usize>(),
        5025,
        "the campaign's action records"
    );

    // The five `Create Portal Gem` records all place a Portal Gem (Objects.kwd
    // record 28) for the Good Player, so they are map furniture, not the
    // Keeper's campaign gem.
    let portal_gem = |bytes: &[u8]| {
        let triggers = TriggersFile::parse(bytes).expect("parse triggers");
        triggers
            .nodes
            .values()
            .filter(|node| node.is_action() && node.kind == 2)
            .map(|node| (node.param_u8(0), node.param_u8(1)))
            .collect::<Vec<_>>()
    };
    let mut records = Vec::new();
    for map in [
        "Level15aTriggers.kld",
        "Level19Triggers.kld",
        "Level20Triggers.kld",
        "level18Triggers.kld",
    ] {
        let bytes = std::fs::read(dir.join(map)).expect("read triggers");
        records.extend(portal_gem(&bytes));
    }
    assert_eq!(records.len(), 5);
    assert!(
        records
            .iter()
            .all(|&(kind, player)| kind == 28 && player == 1),
        "{records:?}"
    );
}

/// The campaign's action vocabulary, pinned against the real maps.
///
/// The core performs every kind here except 2 `Create Portal Gem`, the one it
/// records as inert in `ScriptState::ignored` because the object furniture it
/// creates needs an entity the simulation has no use for (see `PORTING.md`).
/// Pinning the set means a map the loader starts reading differently, or
/// support that quietly regresses, shows up here
/// instead of in play.
///
/// Every shipped realm also steps for a full minute without breaking a rule.
/// This is the smoke test the campaign's own maps never had: it runs their
/// triggers, creature jobs (workshops included), hero walks and traps, then
/// checks the invariants the rest of the core relies on and pins `ignored` at
/// run time, so an action that starts firing unexpectedly fails here rather
/// than only in the static vocabulary check. Ten seconds was enough to find
/// the party-zero recursion; a minute also reaches payday-adjacent timers and
/// the later scripted spawns.
#[test]
fn every_shipped_realm_steps_cleanly() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut realms = 0;
    for level in 0..20u32 {
        let Ok(loaded) = load(&dir, level) else {
            continue;
        };
        let mut world = loaded
            .to_world(level, 7, Difficulty::Normal)
            .expect("a real build");
        realms += 1;
        for _ in 0..60 * freedkii_core::TICKS_PER_SECOND {
            world.step();
        }
        assert!(
            world.mana <= world.mana_max,
            "level {}: mana {} over {} after a minute",
            level + 1,
            world.mana,
            world.mana_max
        );
        assert!(
            world.heart_hp >= 0 && world.heart_hp <= world.heart_max,
            "level {}: heart {} of {} out of range",
            level + 1,
            world.heart_hp,
            world.heart_max
        );
        for hero in &world.heroes {
            assert!(
                hero.hp > 0 && hero.hp <= hero.max_hp,
                "level {}: a {} has {} of {} hit points",
                level + 1,
                hero.kind.name(),
                hero.hp,
                hero.max_hp
            );
        }
        for trap in &world.traps {
            assert!(
                (0..=7).contains(&trap.owner),
                "level {}: a {} trap belongs to player {}",
                level + 1,
                trap.kind.name(),
                trap.owner
            );
        }
        for door in &world.doors {
            assert!(
                (0..=7).contains(&door.owner),
                "level {}: a {} door belongs to player {}",
                level + 1,
                door.kind.name(),
                door.owner
            );
        }
        for creature in &world.creatures {
            assert!(
                creature.hp > 0 && creature.hp <= creature.max_hp(),
                "level {}: a {} has {} of {} hit points",
                level + 1,
                creature.kind.name(),
                creature.hp,
                creature.max_hp()
            );
            assert!(
                (1..=10).contains(&creature.level()),
                "level {}: a {} is level {}",
                level + 1,
                creature.kind.name(),
                creature.level()
            );
        }
        for &kind in &world.script_state.ignored {
            // 2 is speech with no audio subsystem; 34 (`Set Music Level`) calls
            // the game's current-player getter and does nothing else in the
            // shipped executable, so there is nothing to perform.
            assert!(
                kind == 2 || kind == 34,
                "level {}: action {kind} is ignored but not accounted for",
                level + 1
            );
        }
    }
    assert!(realms >= 19, "only {realms} realms loaded");
}

#[test]
fn every_shipped_skirmish_map_steps_cleanly() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let names: Vec<String> = freedkii_level::map_names(&dir)
        .into_iter()
        .filter(|name| !name.to_ascii_lowercase().starts_with("level"))
        .collect();
    assert!(names.len() >= 30, "only {} skirmish maps listed", names.len());
    for name in &names {
        let loaded = load_named(&dir, name).unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut world = loaded
            .to_map_world(7, Difficulty::Normal)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        for _ in 0..60 * freedkii_core::TICKS_PER_SECOND {
            world.step();
        }
        assert!(
            world.mana <= world.mana_max,
            "{name}: mana {} over {}",
            world.mana,
            world.mana_max
        );
        assert!(
            world.heart_hp >= 0 && world.heart_hp <= world.heart_max,
            "{name}: heart {} of {} out of range",
            world.heart_hp,
            world.heart_max
        );
        for hero in &world.heroes {
            assert!(
                hero.hp > 0 && hero.hp <= hero.max_hp,
                "{name}: a {} has {} of {} hit points",
                hero.kind.name(),
                hero.hp,
                hero.max_hp
            );
        }
        for creature in &world.creatures {
            assert!(
                creature.hp > 0 && creature.hp <= creature.max_hp(),
                "{name}: a {} has {} of {} hit points",
                creature.kind.name(),
                creature.hp,
                creature.max_hp()
            );
            assert!(
                (1..=10).contains(&creature.level()),
                "{name}: a {} is level {}",
                creature.kind.name(),
                creature.level()
            );
        }
        for trap in &world.traps {
            assert!(
                (0..=7).contains(&trap.owner),
                "{name}: a {} trap belongs to player {}",
                trap.kind.name(),
                trap.owner
            );
        }
        for door in &world.doors {
            assert!(
                (0..=7).contains(&door.owner),
                "{name}: a {} door belongs to player {}",
                door.kind.name(),
                door.owner
            );
        }
    }
}

#[test]
fn the_campaign_uses_only_the_action_kinds_the_core_accounts_for() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut kinds = std::collections::BTreeSet::new();
    let mut realms = 0;
    for level in 1..=20u32 {
        let Ok(loaded) = load(&dir, level) else {
            continue;
        };
        let Some(script) = loaded.script() else {
            continue;
        };
        realms += 1;
        for node in script.nodes.values() {
            if node.is_action() {
                kinds.insert(node.kind);
            }
        }
    }
    // One shipped realm has no trigger script of its own; the other 19 do.
    assert!(realms >= 19, "only {realms} realms carried a script");
    let expected: std::collections::BTreeSet<u8> = [
        1, 2, 4, 6, 7, 8, 9, 10, 11, 14, 15, 16, 17, 18, 20, 22, 23, 24, 26, 27, 28, 31, 32, 33,
        34, 35, 37, 38, 42, 43, 44, 45, 49, 51,
    ]
    .into_iter()
    .collect();
    assert_eq!(kinds, expected, "the campaign's action kinds changed");
}

/// Rival Keepers are staged from the map's own players, hearts and armies.
///
/// Level 10 is Asmodeus's realm: `Players.kld` names him as player 4 with the
/// eighth AI policy, and the map paints his 5x5 dungeon heart in his colour.
/// The other eight campaign maps that ship a rival are checked for the same
/// shape, so a change to the player or tile reader shows up here.
#[test]
fn rival_keepers_come_from_the_shipped_files() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let loaded = load(&dir, 9).expect("level 10");
    let scenario = loaded.scenario();
    let asmodeus = scenario
        .rivals
        .iter()
        .find(|rival| rival.name == "Asmodeus")
        .expect("level 10 stages Asmodeus");
    assert_eq!(asmodeus.id, 4);
    assert_eq!(asmodeus.personality, 8);
    assert_eq!(asmodeus.creatures.len(), 10);
    assert!(
        loaded.map.to_grid().get(asmodeus.heart_at.0, asmodeus.heart_at.1) == Some(Tile::Heart),
        "the rival's heart tile is a heart"
    );

    let mut with_keepers = 0;
    for level in 1..=20u32 {
        let Ok(loaded) = load(&dir, level) else {
            continue;
        };
        let scenario = loaded.scenario();
        for rival in &scenario.rivals {
            with_keepers += 1;
            assert!(rival.id >= 4, "{level}: rival id {}", rival.id);
            assert!(!rival.name.is_empty(), "{level}: rival has no name");
            assert!(
                loaded.map.to_grid().owner(rival.heart_at.0, rival.heart_at.1) == rival.id,
                "{level}: {}'s heart is owned by another player",
                rival.name
            );
        }
    }
    assert_eq!(with_keepers, 14, "the campaign stages 14 rival Keepers");
}

/// Availability is per player, so each rival Keeper is given the rooms,
/// spells, traps, doors and library steps its own `AVAILABILITY` rows open.
///
/// The rows' player id is the key: a rival's build menu and spell book must be
/// its own, not the human Keeper's, and the realm's researchable rows must be
/// queued for it. The check runs over every campaign level that stages one.
#[test]
fn rivals_get_their_own_availability_rows() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut rivals_checked = 0;
    let mut research_orders = 0;
    for level in 1..=20u32 {
        let Ok(loaded) = load(&dir, level) else {
            continue;
        };
        let Some(variables) = loaded.variables.as_ref() else {
            continue;
        };
        let Ok(world) = loaded.to_world(level, 1, Difficulty::Normal) else {
            continue;
        };
        for rival in &world.rivals {
            rivals_checked += 1;
            let rows = u16::from(rival.id);
            let rooms = variables.available_rooms(rows);
            assert_eq!(
                rival.available_rooms.len(),
                rooms.len(),
                "level {level}: {}'s build menu is its own",
                rival.name
            );
            for room in &rival.available_rooms {
                assert!(
                    rooms.contains(room),
                    "level {level}: {} got a room its rows do not open",
                    rival.name
                );
            }
            // `KeeperSpells.kwd` ships 13 records; two of them (Possession
            // and Create Imp) have no castable `Spell`, so the book is the
            // mapped subset of the rows, exactly as the Keeper's is.
            let spell_ids =
                variables.available_records(freedkii_level::variables::KIND_SPELL, rows);
            let spells: Vec<Spell> = Spell::ALL
                .iter()
                .copied()
                .filter(|spell| spell_ids.contains(&(spell.kwd_index() as i32)))
                .collect();
            assert_eq!(
                rival.available_spells, spells,
                "level {level}: {}'s spell book is its own",
                rival.name
            );
            let trap_ids =
                variables.available_records(freedkii_level::variables::KIND_TRAP, rows);
            let traps: Vec<freedkii_core::TrapKind> = freedkii_core::TrapKind::ALL
                .iter()
                .copied()
                .filter(|kind| trap_ids.contains(&(kind.kwd_index() as i32)))
                .collect();
            assert_eq!(
                rival.available_traps, traps,
                "level {level}: {}'s workshop is its own",
                rival.name
            );
            let door_ids =
                variables.available_records(freedkii_level::variables::KIND_DOOR, rows);
            let doors: Vec<DoorKind> = DoorKind::ALL
                .iter()
                .copied()
                .filter(|kind| door_ids.contains(&(kind.kwd_index() as i32)))
                .collect();
            assert_eq!(
                rival.available_doors, doors,
                "level {level}: {}'s doors are its own",
                rival.name
            );
            if !rival.research_order.is_empty() {
                research_orders += 1;
            }
        }
    }
    assert!(rivals_checked > 0, "the campaign stages rival Keepers");
    assert!(
        research_orders > 0,
        "some rival's own rows leave work for its library"
    );
}

/// The campaign's seas, lava rivers and authored crossings are really there.
/// Water and lava used to be folded into walkable dirt and solid rock; the
/// terrain layer keeps them distinct, so the loader's own codes are the
/// evidence and the core test pins their walkability.
#[test]
fn maps_keep_their_water_lava_and_bridges() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let (mut water, mut lava, mut bridges) = (0, 0, 0);
    for level in 0..=20u32 {
        let Ok(loaded) = load(&dir, level) else {
            continue;
        };
        for tile in loaded.map.tiles() {
            match tile.terrain {
                4 => water += 1,
                5 => lava += 1,
                17 | 26 | 36 => bridges += 1,
                _ => {}
            }
        }
    }
    assert!(water > 0, "the maps paint water");
    assert!(lava > 0, "the maps paint lava");
    assert!(bridges > 0, "the maps paint bridges");
    eprintln!("{water} water, {lava} lava, {bridges} bridge tiles in the campaign");
}

/// The map's free-roaming creatures (record 198) are staged as wild units.
///
/// Every realm from the fifth ships some, often dozens: the twelfth has 19
/// skeletons. Two authored Fairies have a hero-only type, which the core has
/// no monster for, so the campaign stages 86 of the 88 records.
#[test]
fn wild_creatures_come_from_the_shipped_maps() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let fifth = load(&dir, 4).expect("level 5");
    assert_eq!(fifth.scenario().neutrals.len(), 2);

    let twelfth = load(&dir, 11).expect("level 12");
    let wild = twelfth.scenario().neutrals;
    assert_eq!(wild.len(), 19);
    assert!(
        wild.iter().all(|creature| creature.kind == CreatureKind::Skeleton),
        "level 12's wild creatures are skeletons"
    );

    let mut total = 0;
    for level in 0..=20u32 {
        if let Ok(loaded) = load(&dir, level) {
            total += loaded.scenario().neutrals.len();
        }
    }
    assert_eq!(total, 86, "the campaign stages 86 wild creatures");
}

/// Every shipped rotate and follow-camera record names an action point the
/// same script carries, which is the reading the interpreter acts on: action
/// 27 keeps its point in the first parameter and its turn in the next three
/// bytes, action 31 its path in the first and its point in the second.
///
/// The angles are round fractions of a turn (30, 180 and 360 in the shipped
/// levels) and every duration is at least one second, so the scripted camera
/// can be centred and reported rather than guessed at.
#[test]
fn shipped_camera_actions_name_real_action_points() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut rotations = 0;
    let mut paths = 0;
    for level in 0..freedkii_core::CAMPAIGN_LEVELS {
        for part in 0..freedkii_level::part_count(&dir, level) {
            let Ok(loaded) = freedkii_level::load_part(&dir, level, part) else {
                continue;
            };
            let Some(script) = loaded.script() else {
                continue;
            };
            for node in script.nodes.values().filter(|node| node.is_action()) {
                match node.kind {
                    27 => {
                        rotations += 1;
                        let id = node.param_u8(0);
                        assert!(
                            script.action_point(id).is_some(),
                            "level {level} part {part}: a rotation aims at action point {id}"
                        );
                        let angle = node.param_u16(2);
                        assert!(
                            angle % 30 == 0 && angle <= 360,
                            "level {level} part {part}: a rotation turns {angle} units"
                        );
                        assert!(
                            node.param_u32(4) >= 1,
                            "level {level} part {part}: a rotation lasts under a second"
                        );
                    }
                    31 => {
                        paths += 1;
                        let id = node.param_u8(1);
                        assert!(
                            script.action_point(id).is_some(),
                            "level {level} part {part}: a camera path follows action point {id}"
                        );
                    }
                    _ => {}
                }
            }
        }
    }
    assert!(rotations > 0, "the campaign rotates the camera");
    assert!(paths > 0, "the campaign follows camera paths");
}

/// Every tree a placed thing carries starts at a condition in the same map's
/// `Triggers.kld`. Keeper creatures, good creatures and party members all keep
/// the condition id at +24 of their record, the word the original stores as
/// the behaviour's `TriggerRoot`.
#[test]
fn every_placed_tree_starts_at_a_condition() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut maps = 0;
    let mut trees = 0;
    for level in 0..freedkii_core::CAMPAIGN_LEVELS {
        for part in 0..freedkii_level::part_count(&dir, level) {
            let Ok(loaded) = freedkii_level::load_part(&dir, level, part) else {
                continue;
            };
            let (Some(triggers), Some(things)) = (&loaded.triggers, &loaded.things) else {
                continue;
            };
            let mut check = |id: u16, what: &str, at: (i32, i32)| {
                if id == 0 {
                    return;
                }
                let node = triggers.nodes.get(&id).unwrap_or_else(|| {
                    panic!(
                        "{}: {what} at {at:?} starts its tree at {id}, which the map's triggers do not define",
                        loaded.path.display()
                    )
                });
                assert!(
                    node.is_generic(),
                    "{}: {what} at {at:?} starts its tree at {id}, an action node",
                    loaded.path.display()
                );
                trees += 1;
            };
            for thing in &things.things {
                match thing {
                    Thing::Creature(creature) => {
                        check(creature.trigger, "a keeper creature", creature.at)
                    }
                    Thing::GoodCreature(good) => {
                        check(good.creature.trigger, "a good creature", good.creature.at)
                    }
                    Thing::HeroParty { members, .. } => {
                        for member in members {
                            check(member.trigger, "a party member", member.at);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(script) = loaded.script() {
                for trigger in &script.thing_triggers {
                    assert!(
                        !script.roots.contains(trigger),
                        "{}: a placed tree is walked by its own creature, not the level",
                        loaded.path.display()
                    );
                    assert!(
                        script.thing_nodes.contains(trigger),
                        "{}: a placed tree's nodes are cut out of the level walk",
                        loaded.path.display()
                    );
                }
            }
            maps += 1;
        }
    }
    assert!(maps >= 20, "the campaign ships more than {maps} maps");
    assert!(
        trees > 100,
        "only {trees} placed things carry a tree; the campaign ships hundreds"
    );
}



/// Every map the install ships can be started as its own game, and the Setup
/// screen's skirmish maps all stage at least one rival Keeper to fight.
#[test]
fn every_shipped_map_starts_as_its_own_game() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let names = freedkii_level::map_names(&dir);
    assert!(names.len() >= 50, "only {} maps listed", names.len());
    assert!(
        names.iter().any(|name| name == "Alcatraz"),
        "the Setup screen's maps are listed by name"
    );
    assert!(
        !names
            .iter()
            .any(|name| name.eq_ignore_ascii_case("FrontEnd3DLevel")),
        "the front end's own scene is not a playable map"
    );

    // The maps the original's Setup screen offers, in its own order.
    let skirmish = [
        "Alcatraz",
        "Bottleneck",
        "Caverns",
        "Clover",
        "Gonzalez",
        "HeroCove",
        "Hopping",
        "Islands",
        "King Of The Hill",
        "Onslaught",
        "Platform",
        "Siege",
        "Small",
        "Spiral",
        "Swiss Cheese",
        "The Deep End",
        "The Pass",
        "U Turn",
        "Warrens",
    ];
    for name in skirmish {
        let loaded = freedkii_level::load_named(&dir, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let world = loaded
            .to_map_world(name.len() as u64, Difficulty::Normal)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(world.is_skirmish(), "{name}: not a map game");
        assert!(!world.campaign, "{name}: still a campaign level");
        assert_eq!(world.level_name(), name, "{name}: wrong name");
        assert_eq!(world.waves_total, 0, "{name}: campaign wave clock is on");
        assert!(
            !world.rivals.is_empty(),
            "{name}: a skirmish map stages a rival Keeper"
        );
        assert!(
            world.objective().contains("rival"),
            "{name}: objective is {}",
            world.objective()
        );
    }

    // Every other map loads and starts too, named after its own file. The
    // authored `Special [ ... ]` pickups the campaign places live across the
    // shipped maps, not only the twenty scripted campaign levels.
    let mut specials = 0usize;
    let mut spellbooks = 0usize;
    for name in &names {
        let loaded = freedkii_level::load_named(&dir, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(&loaded.name(), name);
        let world = loaded
            .to_map_world(1, Difficulty::Easy)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(world.is_skirmish());
        assert!(
            world
                .specials
                .iter()
                .all(|special| matches!(special.object_id, 117..=129)),
            "{name}: a special outside the Objects.kwd rows"
        );
        specials += world.specials.len();
        // Every placed `Spell Book` (Objects.kwd record 3) names one of the
        // shipped Keeper spells; the nine shipped books are on `Hopping` and
        // `Secret3`.
        for book in &world.spellbooks {
            assert!(
                matches!(book.spell_id, 1 | 2 | 6 | 9 | 11),
                "{name}: unexpected spell book row {}",
                book.spell_id
            );
        }
        spellbooks += world.spellbooks.len();
    }
    assert!(
        specials > 0,
        "the shipped maps place Special [ ... ] pickups"
    );
    assert_eq!(spellbooks, 9, "the shipped maps place nine spell books");
}

/// A fingerprint of everything the simulation would drift on if the walk
/// were not deterministic: the clock, the two purses, and every creature's
/// identity, tile, health and experience.
fn fingerprint(world: &World) -> String {
    let mut out = format!(
        "{}|{}|{}|{}|{}\n",
        world.tick,
        world.gold,
        world.mana,
        world.creatures.len(),
        world.heroes.len()
    );
    for creature in &world.creatures {
        out.push_str(&format!(
            "{} {:?} {} {} {} {}\n",
            creature.id,
            creature.kind,
            creature.at.0,
            creature.at.1,
            creature.hp,
            creature.xp
        ));
    }
    for hero in &world.heroes {
        out.push_str(&format!("h {} {} {}\n", hero.at.0, hero.at.1, hero.hp));
    }
    out
}

/// Every shipped map not only starts: it runs a stretch of game time with its
/// rival Keepers, its own trigger tree and its placed army, stays inside the
/// grid, and loads the same way twice.
///
/// The campaign realms are stepped for thousands of ticks by the winnability
/// harness, but the Setup screen's maps and the secret levels were only ever
/// built and read. This catches a panic or a drift in the walk that only those
/// maps' authors' data reaches.
#[test]
fn every_shipped_map_steps_without_panicking() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let names = freedkii_level::map_names(&dir);
    assert!(names.len() >= 50, "only {} maps listed", names.len());

    for name in &names {
        let loaded =
            freedkii_level::load_named(&dir, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut world = loaded
            .to_map_world(7, Difficulty::Normal)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(world.tick, 0, "{name}: a map starts at tick zero");

        // Eight seconds of game time. Long enough for the rivals' first
        // spells, the wave clock and the placed trees to run.
        for _ in 0..8 * freedkii_core::TICKS_PER_SECOND {
            world.step();
            if world.outcome.is_some() {
                break;
            }
        }
        assert!(world.tick > 0, "{name}: the clock never advanced");
        let width = world.grid.width();
        let height = world.grid.height();
        assert!(
            world.gold < 10_000_000,
            "{name}: gold ran away to {}",
            world.gold
        );
        for creature in &world.creatures {
            assert!(
                creature.at.0 >= 0
                    && creature.at.0 < width
                    && creature.at.1 >= 0
                    && creature.at.1 < height,
                "{name}: {:?} is off the grid at {:?}",
                creature.kind,
                creature.at
            );
            assert!(
                creature.hp >= 0 && creature.hp <= creature.max_hp(),
                "{name}: {:?} has {} of {} hit points",
                creature.kind,
                creature.hp,
                creature.max_hp()
            );
        }
        for hero in &world.heroes {
            assert!(
                hero.at.0 >= 0
                    && hero.at.0 < width
                    && hero.at.1 >= 0
                    && hero.at.1 < height,
                "{name}: a hero is off the grid at {:?}",
                hero.at
            );
        }

        // Two loads of the same map with the same seed must walk identically:
        // nothing in the simulation may read a clock, a hash order or a
        // thread's timing. Three seconds is enough for every source of drift to
        // show up in a creature's tile or the purses.
        let mut first = loaded
            .to_map_world(7, Difficulty::Normal)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut second = loaded
            .to_map_world(7, Difficulty::Normal)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        for _ in 0..3 * freedkii_core::TICKS_PER_SECOND {
            first.step();
            second.step();
        }
        assert_eq!(
            fingerprint(&first),
            fingerprint(&second),
            "{name}: two identical loads diverged"
        );
    }
}

/// The skirmish win is every rival Keeper's heart razed, and no test had ever
/// struck one on a shipped map: the Setup maps were built, stepped and checked
/// for rival armies, but the heart they defend was never touched.
///
/// `Alcatraz` stages one rival, so its heart is the map's whole objective. The
/// test stands one of the Keeper's own soldiers on a floor tile of the rival's
/// heart chamber and holds it there, then watches the heart's hit points fall
/// and the realm fall with the last of them.
#[test]
fn a_keeper_army_razes_a_rival_heart_on_a_shipped_map() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let loaded = freedkii_level::load_named(&dir, "Alcatraz").expect("Alcatraz");
    let mut world = loaded
        .to_map_world(3, Difficulty::Normal)
        .expect("Alcatraz world");
    assert_eq!(world.rivals.len(), 1, "Alcatraz stages one rival");
    let rival_id = world.rivals[0].id;
    assert!(world.rivals[0].alive(), "the rival starts alive");

    // One of the rival's own heart tiles. The strike looks at the eight tiles
    // around a creature plus its own, so standing on the heart is in reach.
    let mut stand = None;
    for y in 0..world.grid.height() {
        for x in 0..world.grid.width() {
            if world.grid.get(x, y) == Some(Tile::Heart) && world.grid.owner(x, y) == rival_id {
                stand = Some((x, y));
                break;
            }
        }
        if stand.is_some() {
            break;
        }
    }
    let stand = stand.expect("the rival's heart is painted on the map");

    let id = world.creatures.iter().map(|c| c.id).max().unwrap_or(0) + 1;
    let mut soldier = freedkii_core::Creature::new(id, CreatureKind::BlackKnight, stand);
    // The local Keeper's creatures carry owner 0.
    soldier.owner = 0;
    soldier.hp = 100_000;
    world.creatures.push(soldier);

    let before = world.rivals[0].heart_hp;
    for _ in 0..2 * freedkii_core::TICKS_PER_SECOND {
        // Hold the soldier on the chamber floor: this is a test of the strike
        // and the win, not of the pathfinder's march across the map.
        if let Some(soldier) = world.creatures.iter_mut().find(|c| c.id == id) {
            soldier.at = stand;
            soldier.cooldown = 0;
        }
        world.step();
    }
    assert!(
        world.rivals[0].heart_hp < before,
        "the soldier struck the rival's heart: {} -> {}",
        before,
        world.rivals[0].heart_hp
    );

    // Take the heart down to a single point and land the last blow.
    world.rivals[0].heart_hp = 1;
    for _ in 0..10 * freedkii_core::TICKS_PER_SECOND {
        if world.outcome.is_some() {
            break;
        }
        if let Some(soldier) = world.creatures.iter_mut().find(|c| c.id == id) {
            soldier.at = stand;
            soldier.cooldown = 0;
        }
        world.step();
    }
    assert_eq!(world.rivals[0].heart_hp, 0, "the rival's heart fell");
    assert!(!world.rivals[0].alive());
    assert_eq!(
        world.outcome,
        Some(freedkii_core::Outcome::Victory),
        "razing the last rival heart wins the map"
    );
}

/// The group order is the port's answer to having no recovered command
/// interface: `World::order_group_move` gives each follower the same
/// walk-to-a-point objective the level script's action 15 uses. This test
/// marches an ordered group across Alcatraz from several tiles away, so the
/// march itself is exercised rather than a creature placed on the heart.
#[test]
fn an_ordered_group_marches_across_the_map_and_razes_the_heart() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let loaded = freedkii_level::load_named(&dir, "Alcatraz").expect("Alcatraz");
    let mut world = loaded
        .to_map_world(3, Difficulty::Normal)
        .expect("Alcatraz world");
    assert_eq!(world.rivals.len(), 1, "Alcatraz stages one rival");

    // The heart is painted as a block of tiles, so the march starts clear of
    // all of them: a creature standing on any heart tile strikes it at once.
    let hearts: Vec<(i32, i32)> = (0..world.grid.height())
        .flat_map(|y| (0..world.grid.width()).map(move |x| (x, y)))
        .filter(|(x, y)| {
            world.grid.get(*x, *y) == Some(Tile::Heart)
                && world.grid.owner(*x, *y) == world.rivals[0].id
        })
        .collect();
    let heart = *hearts.first().expect("the rival's heart is painted on the map");
    let from_heart = |at: (i32, i32)| {
        hearts
            .iter()
            .map(|tile| (at.0 - tile.0).abs() + (at.1 - tile.1).abs())
            .min()
            .unwrap_or(0)
    };

    // A floor tile five to ten steps out with a walk to the heart: close
    // enough to arrive in a bounded number of ticks, far enough that the
    // group must actually march.
    let start = (0..world.grid.height())
        .flat_map(|y| (0..world.grid.width()).map(move |x| (x, y)))
        .filter(|at| world.grid.get(at.0, at.1).is_some_and(Tile::is_walkable))
        .filter(|at| from_heart(*at) > 1)
        .filter(|at| (5..=10).contains(&from_heart(*at)))
        .find(|at| {
            freedkii_core::path_step_for(
                &world.grid,
                &world.doors,
                world.keeper_id(),
                *at,
                heart,
            )
            .is_some()
        })
        .expect("a floor tile within ten steps of the heart");

    let mut ids = Vec::new();
    for _ in 0..3 {
        let id = world.creatures.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        let mut soldier = freedkii_core::Creature::new(id, CreatureKind::BlackKnight, start);
        soldier.owner = 0;
        soldier.hp = 100_000;
        world.creatures.push(soldier);
        world.add_to_group(id).expect("the group takes the soldier");
        ids.push(id);
    }
    assert_eq!(world.order_group_move(heart).expect("the order is given"), 3);
    for id in &ids {
        let soldier = world.creatures.iter().find(|c| c.id == *id).unwrap();
        assert_eq!(soldier.objective, Some(heart), "the soldier holds the order");
        assert_ne!(soldier.at, heart, "the soldier starts away from the heart");
    }

    let mut reached = false;
    let mut razed_at = None;
    for tick in 0..120 * freedkii_core::TICKS_PER_SECOND {
        world.step();
        // The strike against a heart comes before the objective step and
        // ends the creature's turn, so a group that walks up to the heart
        // through the tiles around it stops there and strikes instead of
        // finishing the last step onto the ordered tile. Either outcome is
        // arrival at the heart.
        if !reached {
            reached = ids.iter().any(|id| {
                world
                    .creatures
                    .iter()
                    .find(|c| c.id == *id)
                    .is_some_and(|soldier| {
                        soldier.objective.is_none()
                            || hearts.iter().any(|tile| {
                                (soldier.at.0 - tile.0).abs()
                                    + (soldier.at.1 - tile.1).abs()
                                    <= 1
                            })
                    })
            });
        }
        if world.rivals[0].heart_hp <= 0 {
            razed_at.get_or_insert(tick);
        }
        if world.outcome.is_some() {
            break;
        }
    }
    assert!(reached, "the ordered group reached the rival's heart");
    assert!(
        razed_at.is_some(),
        "the ordered group razed the heart: {} left",
        world.rivals[0].heart_hp
    );
    assert_eq!(world.rivals[0].heart_hp, 0);
    for _ in 0..30 * freedkii_core::TICKS_PER_SECOND {
        if world.outcome.is_some() {
            break;
        }
        world.step();
    }
    assert_eq!(world.outcome, Some(freedkii_core::Outcome::Victory));
}

/// MPD6 has no rival Keeper: its own tree wins it once the level score passes
/// 50,000, through a three-second timer nested under that score condition.
/// The timer only runs if the walker keeps polling a once-only condition's
/// children, so this pins the walker against the shipped map.
#[test]
fn mpd6_wins_on_its_own_score_timer() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let loaded = freedkii_level::load_named(&dir, "MPD6").expect("MPD6");
    let mut world = loaded
        .to_map_world(1, Difficulty::Normal)
        .expect("MPD6 world");
    // The opening tick spends the script's score reset and speech.
    world.step();
    assert_eq!(world.outcome, None);
    // Two Dark Angels and 25 Temple slabs pay 22,500 each; combat makes up
    // the rest of the script's 50,000 threshold. Start after the first second
    // so the timer can record a non-zero start.
    world.score = 50_000;
    world.tick = 2 * freedkii_core::TICKS_PER_SECOND as u64;
    for _ in 0..5 * freedkii_core::TICKS_PER_SECOND {
        world.step();
        if world.outcome.is_some() {
            break;
        }
    }
    assert_eq!(world.outcome, Some(freedkii_core::Outcome::Victory));
    assert!(
        world.log.iter().any(|line| line.contains("The realm is yours")),
        "the script's Win Game ends the map: {:?}",
        world.log
    );
}

/// Every shipped map survives its first six seconds of simulation.
///
/// A world's `step` runs the trigger tree, the rival pass, the room effects,
/// the trap and door timers and every creature's job, so a short run is the
/// cheapest way to walk the combinations a hand-picked map does not cover.
/// Nothing here asserts a rule: the point is that no shipped map panics or
/// stalls the tick, campaign levels included.
#[test]
fn every_shipped_map_survives_its_first_seconds() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let breath = freedkii_core::TICKS_PER_SECOND * 6;

    let mut maps = 0;
    for name in freedkii_level::map_names(&dir) {
        let loaded = load_named(&dir, &name).unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut world = loaded
            .to_map_world(name.len() as u64, Difficulty::Normal)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        for _ in 0..breath {
            world.step();
        }
        maps += 1;
    }
    assert!(maps >= 45, "only {maps} maps ran");

    // The twenty campaign realms run the wave clock and descent on top of the
    // same tick.
    for index in 0..20u32 {
        let loaded = load(&dir, index).unwrap_or_else(|error| panic!("level {}: {error}", index + 1));
        let mut world = loaded
            .to_world(index + 1, u64::from(index) + 1, Difficulty::Normal)
            .unwrap_or_else(|error| panic!("level {}: {error}", index + 1));
        for _ in 0..breath {
            world.step();
        }
    }
}

/// Hero levels are authored in `Things.kld`; the world keeps them so the
/// shipped `Creatures.kwd` spell rows can open (a level-4 Fairy casts).
#[test]
fn shipped_heroes_keep_their_authored_levels() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut above_one = 0usize;
    let mut checked = 0usize;
    for level in 0..20 {
        let Ok(loaded) = load(&dir, level) else {
            continue;
        };
        let scenario = loaded.scenario();
        let world = loaded
            .to_world(level + 1, 1, Difficulty::Normal)
            .unwrap_or_else(|error| panic!("level {}: {error}", level + 1));
        assert_eq!(
            scenario.heroes.len(),
            world.heroes.len(),
            "level {}: every authored hero reaches the world",
            level + 1
        );
        for (placed, hero) in scenario.heroes.iter().zip(&world.heroes) {
            assert_eq!(
                hero.level,
                placed.level.clamp(1, freedkii_core::MAX_LEVEL),
                "level {}: the authored level survives",
                level + 1
            );
            checked += 1;
            if hero.level > 1 {
                above_one += 1;
            }
        }
    }
    eprintln!("checked {checked} authored heroes, {above_one} above level 1");
    assert!(above_one > 0, "some retail map must place a hero above level 1");
}

/// The shipped AI settings block, the four policy bytes at its end and the
/// 15-entry job order in its middle are read out verbatim. The block is the
/// 158 bytes the level record applier copies into the AI object, so its first
/// byte is the personality, its last four are the policy bytes, and bytes
/// 0x1b..0x29 are the job ids the chooser walks in order. What each job id
/// names stays unrecovered, so this pins the structure, the named settings,
/// the shipped value families and the job-order permutations rather than
/// behaviour.
#[test]
fn shipped_players_carry_their_ai_policy_bytes() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut players = 0usize;
    let mut policies = 0usize;
    let mut defaults = 0usize;
    let mut job_orders = std::collections::BTreeSet::new();
    let mut job_defaults = 0usize;
    for level in 0..20 {
        let Ok(loaded) = load(&dir, level) else {
            continue;
        };
        let Some(file) = loaded.players.as_ref() else {
            continue;
        };
        for player in &file.players {
            let policy = player.ai_policy;
            assert_eq!(player.ai_settings.len(), 158);
            assert_eq!(
                &player.ai_settings[154..],
                &policy,
                "level {}: the block ends with the policy bytes",
                level + 1
            );
            assert_eq!(
                player.ai_settings[0], player.ai_type,
                "level {}: the block starts with the personality",
                level + 1
            );
            let order = player.ai_job_order();
            let unique: std::collections::BTreeSet<u8> = order.iter().copied().collect();
            assert_eq!(unique.len(), 15, "level {}: job order {order:?}", level + 1);
            assert!(
                unique.iter().all(|id| (1..=16).contains(id)),
                "level {}: job ids {order:?}",
                level + 1
            );
            if order == [1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16] {
                job_defaults += 1;
            }
            job_orders.insert(order);
            let decoded = player.ai_policy();
            assert_eq!(decoded.probability_of_moving_creature_for_research, policy[0] & 3);
            assert_eq!(decoded.special_search_chance, policy[1]);
            assert_eq!(decoded.special_find_chance, policy[2]);
            assert_eq!(decoded.imprisoned_creature_action, policy[3] & 3);
            assert!(
                policy[0] <= 2 && policy[1] <= 1,
                "level {}: shipped policy head {policy:?}",
                level + 1
            );
            assert!(
                matches!(policy[2], 0 | 20 | 50 | 90),
                "level {}: shipped policy share {policy:?}",
                level + 1
            );
            assert!(
                policy[3] <= 2,
                "level {}: shipped policy tail {policy:?}",
                level + 1
            );
            players += 1;
            if policy != [0, 0, 0, 0] {
                policies += 1;
            }
            if policy == [0, 1, 90, 0] {
                defaults += 1;
            }
        }
    }
    eprintln!(
        "{players} shipped players, {policies} with a policy, {defaults} at the (0, 1, 90, 0) default, \
         {} job orders ({job_defaults} at the campaign default)",
        job_orders.len()
    );
    assert!(policies > 0, "some retail player must carry a policy");
    assert!(defaults > 0, "the campaign default must appear");
    assert!(job_defaults > 0, "the campaign job order must appear");
    assert!(
        job_orders.len() > 1,
        "some shipped player must reorder the jobs"
    );
}

/// Level 7 is the realm that authors no starting gold at all and whose cavern
/// touches two seams. This is the port's scripted opening on it: work the two
/// seams, dig ground out below the heart for rooms, and spend what is banked.
/// It stops short of the invasion, pinning the opening the realm needs: an
/// economy that pays for rooms, and a heart still standing when the second
/// wave has come. The realm itself is winnable; see
/// `level_seven_can_be_won`.
#[test]
fn level_seven_banks_a_real_opening() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let level = load(&dir, 6).expect("level 7");
    let mut world = level
        .to_world(6, 1, Difficulty::Normal)
        .expect("level 7 world");
    assert_eq!(world.gold, 0, "level 7 authors no starting gold");
    assert_eq!(world.heart_hp, 3_000, "level 7's heart");

    // The two seams the cavern touches, and a block below the heart for
    // rooms. An order that no longer needs digging is refused, which is fine:
    // the script re-issues them as the ground changes.
    let seams = [(2, 14), (8, 15)];
    let rooms: Vec<(i32, i32)> = (18..23)
        .flat_map(|y| (1..10).map(move |x| (x, y)))
        .collect();
    let order = |world: &mut World| {
        for (x, y) in seams.iter().chain(rooms.iter()) {
            let _ = world.dig(*x, *y);
        }
    };
    order(&mut world);

    let mut ticks = 0;
    while ticks < 6_000 {
        world.step();
        ticks += 1;
        let _ = world.build(1, 18, 2, 2, RoomKind::Treasury);
        let _ = world.build(3, 18, 2, 2, RoomKind::Lair);
        let _ = world.summon(CreatureKind::Goblin);
        if ticks % 250 == 0 {
            order(&mut world);
        }
    }

    assert!(
        world.gold_mined >= 200,
        "the seams paid {} gold; a treasury tile costs 200",
        world.gold_mined
    );
    assert!(
        world.waves_spawned >= 2,
        "the opening should outlast a wave; {} came",
        world.waves_spawned
    );
    assert!(
        world.heart_hp > 0,
        "the heart fell inside the opening ({ticks} ticks, {} waves)",
        world.waves_spawned
    );
    eprintln!(
        "level 7 opening: {} gold, {} mined, {} creatures, {} heroes, {} waves, heart {}",
        world.gold,
        world.gold_mined,
        world.creatures.len(),
        world.heroes.len(),
        world.waves_spawned,
        world.heart_hp
    );
}

/// Level 7 can be won, and this is the playthrough that does it.
///
/// The realm authors no starting gold, four imps, a sealed heart chamber and a
/// garrison of twenty-five giants and wizards, so the opening has to be paid
/// for out of the seams the heart touches and the gold the north corridor
/// holds. The realm's own rules then supply the army: its Keeper has
/// Thunderbolt, its mana pool is 200000, and a Warlock is a 6000-mana summon
/// that the Keeper can call without research. The earlier scripted opening lost
/// because it mined exactly two tiles, spent the run digging a solid-rock block,
/// never cast a spell and summoned goblins alone — not because the realm was
/// unwinnable. With the seams worked, a training room up and every spare point
/// of mana going into warlocks and Thunderbolt, the heart holds and the
/// guardian falls at wave ten.
#[test]
fn level_seven_can_be_won() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let level = load(&dir, 6).expect("level 7");
    let mut world = level
        .to_world(6, 1, Difficulty::Normal)
        .expect("level 7 world");
    assert_eq!(world.gold, 0, "level 7 authors no starting gold");

    // The seams the heart and its shaft touch, and the gold the north corridor
    // reaches; then a block under the heart for rooms.
    let seams = [
        (2, 14),
        (8, 15),
        (6, 7),
        (6, 5),
        (7, 5),
        (8, 5),
        (9, 5),
        (14, 3),
        (14, 2),
        (15, 2),
        (15, 3),
        (16, 3),
        (17, 3),
    ];
    let block: Vec<(i32, i32)> = (18..22)
        .flat_map(|y| (1..6).map(move |x| (x, y)))
        .collect();
    let order = |world: &mut World| {
        for (x, y) in seams.iter().chain(block.iter()) {
            let _ = world.dig(*x, *y);
        }
        let _ = world.build(1, 18, 2, 2, RoomKind::Treasury);
        let _ = world.build(1, 20, 2, 2, RoomKind::Lair);
        let _ = world.build(3, 18, 2, 2, RoomKind::Hatchery);
        let _ = world.build(3, 20, 2, 2, RoomKind::TrainingRoom);
        let _ = world.summon(CreatureKind::Warlock);
    };
    order(&mut world);

    let mut ticks = 0;
    while ticks < 20_000 && world.outcome.is_none() {
        world.step();
        ticks += 1;
        if ticks % 200 == 0 {
            order(&mut world);
            if ticks >= 800 {
                let _ = world.cast(Spell::Thunderbolt);
                let _ = world.cast(Spell::Thunderbolt);
            }
        }
    }

    assert_eq!(
        world.outcome,
        Some(Outcome::Victory),
        "level 7 ended without a win after {ticks} ticks ({} waves, heart {})",
        world.waves_spawned,
        world.heart_hp
    );
    assert!(
        world.gem_claimed,
        "the win should be the guardian's Portal Gem"
    );
    assert_eq!(world.waves_spawned, world.waves_total, "the last wave came");
    assert!(world.heart_hp > 0, "the heart survived the campaign");
    eprintln!(
        "level 7 won: {} ticks, {} waves, {} creatures, {} gold mined, heart {}",
        ticks,
        world.waves_spawned,
        world.creatures.len(),
        world.gold_mined,
        world.heart_hp
    );
}
