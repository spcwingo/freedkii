//! A long, opt-in sweep that plays every shipped realm with the same adaptive
//! player the generated-campaign test uses, and prints what happened.
//!
//! The realm is decided by its Portal Gem. Several realms attach the Gem to a
//! placed boss at start and seal that boss behind hero gates and rock; the
//! army holds at the heart, so it never reaches those chambers. Keeper damage
//! spells still do: the port draws no fog of war, and its Inferno lands on the
//! clicked tile with a recovered radius (the tier amount in tiles, covering
//! the whole map) while its Tremor deals no health damage, as shipped (see
//! `docs/TREMOR_INFERNO_NOTES.md`). So mana alone can claim such a Gem before
//! its wave. A victory here is therefore not the same as clearing every wave,
//! and a defeat records the generic strategy's limits rather than an
//! unwinnable map. Its block builder searches contiguous `Floor` or `Dirt`,
//! the terrain `World::build` accepts, across the realm's actual grid, so a
//! heart area that offers either can raise the rooms its summon plan expects.
//! Set `DK2_DATA` to the game's `Data` directory and run with `--ignored`; in
//! release mode the sweep takes about a minute and exists to record a
//! baseline, not to gate the ordinary suite.

use freedkii_core::{CreatureKind, Difficulty, Outcome, RoomKind, Spell, Tile, World};
use freedkii_level::load;
use std::path::{Path, PathBuf};

fn maps_dir() -> Option<PathBuf> {
    let data = std::env::var("DK2_DATA").ok()?;
    let dir = Path::new(&data).join("editor").join("maps");
    dir.is_dir().then_some(dir)
}

/// Build a rectangular room on the nearest block of free ground.
///
/// The old harness laid every room as a single tile, which counts as one
/// room but gives no room its area effect. A player digs a room out as a
/// block, so this searches the whole realm grid for `w`x`h` floor whose
/// top-left corner is closest to the heart and builds the whole block at once.
/// It uses the grid's own dimensions because retail realms are much larger
/// than the 40x24 generated campaign maps. It accepts `Floor` or `Dirt`,
/// matching what `World::build` allows for an ordinary room.
fn build_block_near_heart(world: &mut World, room: RoomKind, w: i32, h: i32) -> bool {
    let mut best: Option<((i32, i32), i32)> = None;
    for y in 0..=world.grid.height() - h {
        for x in 0..=world.grid.width() - w {
            let free = (y..y + h).all(|ty| {
                (x..x + w).all(|tx| {
                    matches!(
                        world.grid.get(tx, ty),
                        Some(Tile::Floor | Tile::Dirt)
                    )
                })
            });
            if !free {
                continue;
            }
            let distance = (x - world.heart_at.0).abs() + (y - world.heart_at.1).abs();
            match best {
                Some((_, known)) if known <= distance => {}
                _ => best = Some(((x, y), distance)),
            }
        }
    }
    match best {
        Some((at, _)) => world.build(at.0, at.1, w, h, room).is_ok(),
        None => false,
    }
}

#[test]
fn block_builder_accepts_dirt_and_floor() {
    let mut world = World::start(23, 0);
    for y in 0..world.grid.height() {
        for x in 0..world.grid.width() {
            world.grid.set(x, y, Tile::Rock);
        }
    }
    world
        .grid
        .set(world.heart_at.0, world.heart_at.1, Tile::Heart);
    for y in 3..5 {
        for x in 3..5 {
            world.grid.set(x, y, Tile::Dirt);
        }
    }
    world.gold = 10_000;
    world.make_room_available(RoomKind::Hatchery);
    assert!(
        build_block_near_heart(&mut world, RoomKind::Hatchery, 2, 2),
        "a dirt block should be buildable"
    );
    assert_eq!(world.grid.get(3, 3), Some(Tile::Hatchery));
    assert_eq!(world.grid.get(4, 4), Some(Tile::Hatchery));
    for y in 6..8 {
        for x in 6..8 {
            world.grid.set(x, y, Tile::Floor);
        }
    }
    world.make_room_available(RoomKind::Lair);
    assert!(
        build_block_near_heart(&mut world, RoomKind::Lair, 2, 2),
        "a floor block should still be buildable"
    );
    assert_eq!(world.grid.get(6, 6), Some(Tile::Lair));
    assert_eq!(world.grid.get(7, 7), Some(Tile::Lair));
}

#[test]
#[ignore = "long: plays all twenty retail realms for up to 20000 ticks"]
fn every_retail_realm_reaches_a_decisive_outcome() {
    let Some(dir) = maps_dir() else {
        eprintln!("skipping: set DK2_DATA to the Data directory");
        return;
    };
    let mut victories = Vec::new();
    let mut defeats = Vec::new();
    for level in 0..freedkii_core::CAMPAIGN_LEVELS {
        let map = load(&dir, level).unwrap_or_else(|error| panic!("level {}: {error}", level + 1));
        let mut world = map
            .to_world(level, 23, Difficulty::Normal)
            .unwrap_or_else(|error| panic!("level {}: {error}", level + 1));
        let mut seams: Vec<(i32, i32)> = (0..world.grid.height())
            .flat_map(|y| (0..world.grid.width()).map(move |x| (x, y)))
            .filter(|&(x, y)| matches!(world.grid.get(x, y), Some(Tile::Gold) | Some(Tile::Gems)))
            .collect();
        // Row-major discovery order starves the seams beside the heart when
        // the realm is large. Queue the nearest seams first so the imps dig
        // the closer income before the distant ones.
        seams.sort_by_key(|&(x, y)| {
            (x - world.heart_at.0).abs() + (y - world.heart_at.1).abs()
        });
        // Room, how many, and the block size a player would dig. Training
        // and guard rooms are in the plan because the old harness left them
        // out while still expecting an army to hold the heart.
        let plan = [
            (RoomKind::Treasury, 3, 4, 3),
            (RoomKind::Hatchery, 2, 3, 2),
            (RoomKind::Lair, 2, 3, 2),
            (RoomKind::Library, 2, 3, 2),
            (RoomKind::TrainingRoom, 2, 3, 2),
            (RoomKind::GuardRoom, 2, 2, 2),
            (RoomKind::Workshop, 1, 2, 2),
            (RoomKind::Prison, 1, 2, 2),
            (RoomKind::Temple, 1, 2, 2),
            (RoomKind::Graveyard, 1, 2, 2),
        ];
        let mut ticks = 0;
        while ticks < 20_000 && world.outcome.is_none() {
            if ticks % 10 == 0 {
                for &(x, y) in &seams {
                    let _ = world.dig(x, y);
                }
                for (room, want, w, h) in plan {
                    if !world.room_available(room)
                        || world.room_count(room) >= want
                    {
                        continue;
                    }
                    // Hold the gold for this higher-priority room instead of
                    // spending it on a cheaper room later in the plan.
                    let cost = room.cost().saturating_mul((w * h) as u32);
                    if world.gold < cost {
                        break;
                    }
                    let mut guard = 0;
                    while world.room_count(room) < want && guard < want * 4 {
                        guard += 1;
                        if !build_block_near_heart(&mut world, room, w, h) {
                            break;
                        }
                    }
                }
                for kind in [
                    CreatureKind::DarkAngel,
                    CreatureKind::BlackKnight,
                    CreatureKind::BileDemon,
                    CreatureKind::Vampire,
                    CreatureKind::Salamander,
                    CreatureKind::Troll,
                    CreatureKind::Mistress,
                    CreatureKind::Warlock,
                    CreatureKind::DarkElf,
                    CreatureKind::Skeleton,
                    CreatureKind::Goblin,
                ] {
                    let _ = world.summon(kind);
                }
                let target = world
                    .heroes
                    .iter()
                    .filter(|hero| hero.hp > 0)
                    .min_by_key(|hero| {
                        (hero.at.0 - world.heart_at.0).abs()
                            + (hero.at.1 - world.heart_at.1).abs()
                    })
                    .map(|hero| hero.at);
                if let Some(at) = target {
                    while world.cast_at(Spell::Thunderbolt, at).is_ok() {}
                    while world.cast_at(Spell::Inferno, at).is_ok() {}
                    if world.heroes.iter().filter(|hero| hero.hp > 0).count() > 8 {
                        while world.cast_at(Spell::Turncoat, at).is_ok() {}
                    }
                }
                let army: Vec<u32> = world
                    .creatures
                    .iter()
                    .filter(|creature| !creature.is_rival(world.keeper_id()))
                    .map(|creature| creature.id)
                    .collect();
                for id in army {
                    let _ = world.creature_attack(id);
                }
                let keeper = world.keeper_id();
                if let Some(at) = world
                    .creatures
                    .iter()
                    .filter(|creature| {
                        !creature.is_rival(keeper) && creature.hp < creature.max_hp()
                    })
                    .min_by_key(|creature| creature.hp * 100 / creature.max_hp().max(1))
                    .map(|creature| creature.at)
                {
                    let _ = world.cast_at(Spell::Heal, at);
                }
                while world.cast(Spell::Tremor).is_ok() {}
            }
            world.step();
            ticks += 1;
        }
        let outcome = match world.outcome {
            Some(Outcome::Victory) => {
                victories.push(level + 1);
                "victory"
            }
            Some(Outcome::Defeat) => {
                defeats.push(level + 1);
                "defeat"
            }
            None => panic!("level {} did not resolve inside 20000 ticks", level + 1),
        };
        let keeper = world.keeper_id();
        let own = world
            .creatures
            .iter()
            .filter(|creature| !creature.is_rival(keeper) && creature.hp > 0)
            .count();
        let rival = world
            .creatures
            .iter()
            .filter(|creature| creature.is_rival(keeper) && creature.hp > 0)
            .count();
        eprintln!(
            "level {:02} {outcome:7} ticks={ticks:5} waves={}/{} heart={} gold={} mined={} own={} rival={} creatures={} heroes={}",
            level + 1,
            world.waves_spawned,
            world.waves_total,
            world.heart_hp,
            world.gold,
            world.gold_mined,
            own,
            rival,
            world.creatures.len(),
            world.heroes.len()
        );
    }
    eprintln!("victories: {victories:?}");
    eprintln!("defeats: {defeats:?}");
}
