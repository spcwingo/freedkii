//! Pins the shipped `Creatures.kwd` stat fields to the constants the core
//! simulates with, so the table and the code cannot drift apart.
//!
//! Health (`0x0F0C`) and melee damage (`0x0F14`) are `u16` fixed-point tenths;
//! payday wage (`0x0F1C`) is a whole `u16`. The core keeps the published whole
//! numbers, so a stored 66.6 (the game's truncation of 67) rounds back to 67.
//! The research skill at `0x0F08` is a `u16` the game divides by the level's
//! cadence word (`+0x1182`, 4 in all 56 shipped levels) with a floor of 1.

use std::fs;
use std::path::PathBuf;

use freedkii_core::{CreatureKind, HeroKind};
use freedkii_kwd::Table;

fn editor_dir() -> Option<PathBuf> {
    let root = std::env::var_os("DK2_DATA")?;
    let dir = PathBuf::from(root).join("editor");
    dir.is_dir().then_some(dir)
}

fn creature_bytes() -> Option<Vec<u8>> {
    let dir = editor_dir()?;
    fs::read(dir.join("Creatures.kwd")).ok()
}

fn word(record: &[u8], offset: usize) -> i32 {
    i32::from(u16::from_le_bytes([record[offset], record[offset + 1]]))
}

fn tenths(value: i32) -> i32 {
    (value + 5) / 10
}

#[test]
fn keeper_creature_stats_match_the_core() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // (1-based record id, core kind, shipped name)
    let keeper = [
        (1u32, CreatureKind::Imp, "Imp"),
        (3, CreatureKind::BileDemon, "Bile Demon"),
        (4, CreatureKind::Mistress, "Mistress"),
        (5, CreatureKind::Warlock, "Warlock"),
        (6, CreatureKind::DarkElf, "Dark Elf"),
        (7, CreatureKind::Goblin, "Goblin"),
        (8, CreatureKind::Vampire, "Vampire"),
        (9, CreatureKind::Skeleton, "Skeleton"),
        (10, CreatureKind::Troll, "Troll"),
        (11, CreatureKind::Salamander, "Salamander"),
        (22, CreatureKind::BlackKnight, "Black Knight"),
        (23, CreatureKind::DarkAngel, "Dark Angel"),
        (27, CreatureKind::Horny, "Horny"),
    ];

    for (id, kind, name) in keeper {
        let index = id as usize - 1;
        assert_eq!(
            table.name(index).unwrap().trim(),
            name,
            "record {id} is {name}"
        );
        assert_eq!(kind.kwd_index(), id as u8, "{name} kwd id");
        let record = table.record(index).unwrap();
        assert_eq!(
            tenths(word(record, 0x0F0C)),
            kind.base_hp(),
            "{name} health"
        );
        assert_eq!(
            tenths(word(record, 0x0F14)),
            kind.base_damage(),
            "{name} damage"
        );
        assert_eq!(word(record, 0x0F1C), kind.pay() as i32, "{name} pay");
        let skill = word(record, 0x0F08);
        let rate = if skill == 0 {
            0
        } else {
            ((skill / 4) as u32).max(1)
        };
        assert_eq!(rate, kind.research_rate(), "{name} research skill");
    }

    assert_eq!(table.count(), 44, "the table ships 44 creature records");
}

#[test]
fn hero_stats_match_the_core() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // Every hero type's own base record: the ones `freedkii-level` maps the
    // level data's good-creature ids to.
    let heroes = [
        (13u32, HeroKind::Knight, "Knight"),
        (14, HeroKind::Dwarf, "Dwarf"),
        (15, HeroKind::Giant, "Giant"),
        (16, HeroKind::Wizard, "Wizard"),
        (17, HeroKind::ElvenArcher, "Elven Archer"),
        (18, HeroKind::Thief, "Thief"),
        (19, HeroKind::Monk, "Monk"),
        (20, HeroKind::Fairy, "Fairy"),
        (22, HeroKind::BlackKnight, "Black Knight"),
        (25, HeroKind::Guard, "Guard"),
    ];

    for (id, kind, name) in heroes {
        let index = id as usize - 1;
        assert_eq!(
            table.name(index).unwrap().trim(),
            name,
            "record {id} is {name}"
        );
        let record = table.record(index).unwrap();
        assert_eq!(
            tenths(word(record, 0x0F0C)),
            kind.base_hp(),
            "{name} health"
        );
        assert_eq!(tenths(word(record, 0x0F14)), kind.damage(), "{name} damage");
    }
}
