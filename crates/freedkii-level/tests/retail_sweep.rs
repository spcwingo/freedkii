//! A long, opt-in sweep that plays every shipped realm with the same adaptive
//! player the generated-campaign test uses, and prints what happened.
//!
//! The realm is decided by its Portal Gem. Several realms attach the Gem to a
//! placed boss at start and seal that boss behind hero gates and rock; the
//! army holds at the heart, so it never reaches those chambers. Keeper damage
//! spells still do: the port draws no fog of war, and Tremor and Inferno hit
//! every hero in the realm, so mana alone can claim such a Gem before its
//! wave. A victory here is therefore not the same as clearing every wave, and
//! a defeat records the generic strategy's limits rather than an unwinnable
//! map. Set `DK2_DATA` to the game's `Data` directory and run with `--ignored`;
//! the sweep takes about twenty minutes and exists to record a baseline, not
//! to gate the ordinary suite.

use freedkii_core::{CreatureKind, Difficulty, Outcome, RoomKind, Spell, Tile, World};
use freedkii_level::load;
use std::path::{Path, PathBuf};

fn maps_dir() -> Option<PathBuf> {
    let data = std::env::var("DK2_DATA").ok()?;
    let dir = Path::new(&data).join("editor").join("maps");
    dir.is_dir().then_some(dir)
}

fn build_one_near_heart(world: &mut World, room: RoomKind) -> bool {
    let mut best: Option<((i32, i32), i32)> = None;
    for y in 0..freedkii_core::MAP_HEIGHT {
        for x in 0..freedkii_core::MAP_WIDTH {
            if world.grid.get(x, y) != Some(Tile::Floor) {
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
        Some((at, _)) => world.build(at.0, at.1, 1, 1, room).is_ok(),
        None => false,
    }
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
        let seams: Vec<(i32, i32)> = (0..freedkii_core::MAP_HEIGHT)
            .flat_map(|y| (0..freedkii_core::MAP_WIDTH).map(move |x| (x, y)))
            .filter(|&(x, y)| matches!(world.grid.get(x, y), Some(Tile::Gold) | Some(Tile::Gems)))
            .collect();
        let plan = [
            (RoomKind::Treasury, 10),
            (RoomKind::Hatchery, 4),
            (RoomKind::Lair, 4),
            (RoomKind::Library, 6),
            (RoomKind::GuardRoom, 2),
            (RoomKind::Workshop, 1),
            (RoomKind::Prison, 1),
            (RoomKind::Temple, 1),
            (RoomKind::Graveyard, 2),
        ];
        let mut ticks = 0;
        while ticks < 20_000 && world.outcome.is_none() {
            if ticks % 10 == 0 {
                for &(x, y) in &seams {
                    let _ = world.dig(x, y);
                }
                for (room, want) in plan {
                    let mut guard = 0;
                    while world.room_count(room) < want && guard < want * 4 {
                        guard += 1;
                        if !build_one_near_heart(&mut world, room) {
                            break;
                        }
                    }
                }
                let imps = world
                    .creatures
                    .iter()
                    .filter(|creature| creature.kind == CreatureKind::Imp)
                    .count();
                for kind in [
                    CreatureKind::BlackKnight,
                    CreatureKind::DarkAngel,
                    CreatureKind::Mistress,
                    CreatureKind::Salamander,
                    CreatureKind::Vampire,
                    CreatureKind::Troll,
                    CreatureKind::Warlock,
                    CreatureKind::Goblin,
                    CreatureKind::Skeleton,
                ] {
                    let _ = world.summon(kind);
                }
                if imps < 12 {
                    let _ = world.summon(CreatureKind::Imp);
                }
                if let Some(at) = world.heroes.first().map(|hero| hero.at) {
                    while world.cast_at(Spell::Thunderbolt, at).is_ok() {}
                    while world.cast_at(Spell::Inferno, at).is_ok() {}
                    if world.heroes.len() > 8 {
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
        eprintln!(
            "level {:02} {outcome:7} ticks={ticks:5} waves={}/{} heart={} gold={} mined={} army={} heroes={}",
            level + 1,
            world.waves_spawned,
            world.waves_total,
            world.heart_hp,
            world.gold,
            world.gold_mined,
            world.creatures.len(),
            world.heroes.len()
        );
    }
    eprintln!("victories: {victories:?}");
    eprintln!("defeats: {defeats:?}");
}
