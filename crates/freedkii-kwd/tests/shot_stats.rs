//! Pins the `Shots.kwd` columns the shot impact actually reads.
//!
//! `FUN_004a33f0(hit_thing, tile)` is the damage: it takes the shot thing's
//! `Data1` (`+0x13c`), doubles it in sniper mode, and hands the negative to
//! `FUN_004a98b0`, the one health entry point. The shot constructor fills
//! `Data1` from the compact definition's dword `+0x37`, and the definition
//! copier fills that from `+0x120` — record `+0x98`, since a shot definition is
//! its record plus `0x88`. So `+0x98` is a signed dword of damage, and the
//! `+0xac`/`+0xae` words beside it are not read at runtime at all.
//!
//! The collision handler only takes that path for definitions whose byte
//! `+0x6b` is 7 (record `+0xc5`), which is the shipped set of solid
//! projectiles; the magic shots are traced by `FUN_004a8c00` and reach the same
//! function.

use std::fs;
use std::path::PathBuf;

use freedkii_kwd::Table;

fn shots_bytes() -> Option<Vec<u8>> {
    let root = std::env::var_os("DK2_DATA")?;
    let dir = PathBuf::from(root).join("editor");
    if !dir.is_dir() {
        return None;
    }
    fs::read(dir.join("Shots.kwd")).ok()
}

fn keeper_spells_bytes() -> Option<Vec<u8>> {
    let root = std::env::var_os("DK2_DATA")?;
    let dir = PathBuf::from(root).join("editor");
    if !dir.is_dir() {
        return None;
    }
    fs::read(dir.join("KeeperSpells.kwd")).ok()
}

fn dword(record: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes([
        record[offset],
        record[offset + 1],
        record[offset + 2],
        record[offset + 3],
    ])
}

fn word(record: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([record[offset], record[offset + 1]])
}

fn index_of(table: &Table<'_>, name: &str) -> usize {
    (0..table.count() as usize)
        .find(|&i| table.name(i).map(str::trim).ok() == Some(name))
        .unwrap_or_else(|| panic!("{name} is a shipped shot"))
}

#[test]
fn a_shots_own_column_is_the_projectile_damage() {
    let Some(bytes) = shots_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // The values `FUN_004a33f0` would subtract, before the 0..255/128 scale.
    let damage = [
        ("Fireball", 50),
        ("Arrow", 100),
        ("Guided Bolt", 100),
        ("Salamander Spit", 50),
        ("Cannon Ball", 50),
        ("Firebomb", 250),
        ("Fire Bomb Explosion", 250),
        ("Thunderbolt", 25),
        ("Tremor", 64),
        ("Inferno", 100),
        ("Create Reaper Shot", 20),
        ("Knives", 0),
    ];
    for (name, expected) in damage {
        let record = table.record(index_of(&table, name)).unwrap();
        assert_eq!(dword(record, 0x98), expected, "{name} damage");
    }

    // The impact reads it as a dword, and the neighbouring 0x9c is its own
    // value (Firebomb's Data2 is 3), so the two do not overlap.
    let firebomb = table.record(index_of(&table, "Firebomb")).unwrap();
    assert_eq!(word(firebomb, 0x9c), 3, "Firebomb Data2");
}

#[test]
fn the_impact_flag_marks_the_solid_projectiles() {
    let Some(bytes) = shots_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // `FUN_004a2d30` compares the definition byte at 0x14d (record 0xc5)
    // against 7 before calling the damage path.
    let projectiles = [
        "Fireball",
        "Knives",
        "Arrow",
        "Firebomb",
        "Guided Bolt",
        "Chicken Arrow",
        "Disruption",
        "Cannon Ball",
        "Salamander Spit",
        "Elven  Archer Sure Shot",
        "Salamander Fireball",
        "Firebomb2",
        "Door Fireball",
        "Reaper Fireball",
    ];
    for name in projectiles {
        let record = table.record(index_of(&table, name)).unwrap();
        assert_eq!(record[0xc5], 7, "{name} is a solid projectile");
    }

    // The spells do not carry it, and they still carry damage: they reach the
    // same function from the beam tracer instead.
    for name in ["Thunderbolt", "Inferno", "Tremor", "Fear", "Chicken"] {
        let record = table.record(index_of(&table, name)).unwrap();
        assert_ne!(record[0xc5], 7, "{name} is not a projectile impact");
    }
    let tremor = table.record(index_of(&table, "Tremor")).unwrap();
    assert!(dword(tremor, 0x98) > 0, "Tremor still has damage to apply");
}

#[test]
fn a_keeper_spell_names_the_shot_it_casts() {
    let (Some(shots), Some(spells)) = (shots_bytes(), keeper_spells_bytes()) else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let shots = Table::parse(&shots).unwrap();
    let spells = Table::parse(&spells).unwrap();

    // The byte at +0xF0 is the shot id, and it is the only column that lines up
    // with `Shots.kwd`'s 1-based ids across these four spells.
    let expected = [
        ("Thunderbolt", 21u32),
        ("Tremor", 24),
        ("Inferno", 15),
        ("OneShotReaper", 46),
    ];
    let mut columns = Vec::new();
    for offset in 0..spells.stride() as usize {
        if expected.iter().all(|(name, shot)| {
            spells
                .record(index_of(&spells, name))
                .is_ok_and(|record| u32::from(record[offset]) == *shot)
        }) {
            columns.push(offset);
        }
    }
    assert_eq!(columns, vec![0x0f0], "one column names the shot");

    for (name, shot) in expected {
        let record = spells.record(index_of(&spells, name)).unwrap();
        assert_eq!(u32::from(record[0xf0]), shot, "{name} casts shot {shot}");
        let shot_record = shots.record(shot as usize - 1).unwrap();
        assert_eq!(
            word(shot_record, 0xbe),
            shot as u16,
            "shot {shot} is the record at its own id"
        );
    }
}

#[test]
fn the_impact_handler_slot_names_the_effect() {
    let Some(bytes) = shots_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // `FUN_004a4670(mask)` tests the compact definition's dword `+0x3f` (record
    // `+0xa0`) and then calls the handler named by byte `+0x6c`, which the
    // copier `0x564990` fills from `param_1[199]` (record `+0xc7`). The handler
    // table at `0x690ee0` is 0x11 bytes a record, so the byte is a slot, not a
    // shot id, and it resolves to the effect the row applies.
    let slots = [
        ("Create Creature", 1u8),
        ("Create Object", 2),
        ("Modify Health", 3),
        ("Increase Speed", 4),
        ("Descrease Speed", 4),
        ("Modify Armour", 5),
        ("Modify Mana", 6),
        ("Thunderbolt", 9),
        ("Lightning Trap Shot", 9),
        ("Invulnerable", 10),
        ("Mistress Freeze", 11),
        ("Freeze Trap Shot", 11),
        ("Alarm", 12),
        ("Turncoat", 13),
        ("Chicken", 15),
        ("Cyclone", 17),
        ("Fly Cyclone", 17),
        ("Raise Dead", 18),
        ("Invisible", 20),
        ("Fear", 21),
        ("Possess Creature", 26),
        ("Tremor", 27),
        ("Guided Bolt", 28),
        ("Reaper Fireball", 29),
        ("Inferno", 30),
        ("Fart", 31),
        ("Gas Trap Cloud", 31),
        ("Create Reaper Shot", 33),
        ("Heal Instant Shot", 34),
        ("Hail Storm Instant Hit", 34),
        ("Skeleton Army Shot", 34),
        ("Drain", 35),
        ("Create Single Creature", 36),
    ];
    for (name, slot) in slots {
        let record = table.record(index_of(&table, name)).unwrap();
        assert_eq!(record[0xc7], slot, "{name} selects impact slot {slot}");
    }

    // The mask column proves the same pairing: the call sites pass exactly
    // these bits (`0x2`, `0x4`, `0x8`, `0x40`, `0x80`).
    for (name, mask) in [
        ("Create Creature", 0x80i32),
        ("Modify Health", 0x4),
        ("Thunderbolt", 0x40),
        ("Fart", 0x2),
    ] {
        let record = table.record(index_of(&table, name)).unwrap();
        assert_eq!(dword(record, 0xa0), mask, "{name} impact mask");
    }

    // Six slots are filled but selected by no shipped row: 7, 8, 14, 16, 19
    // and 32. Slot 7 is `0x4a5550`, which grants or removes one level's worth
    // of experience, so that effect never runs on shipped data.
    let used: Vec<u8> = (0..table.count() as usize)
        .map(|i| table.record(i).unwrap()[0xc7])
        .collect();
    for unused in [7u8, 8, 14, 16, 19, 32] {
        assert!(!used.contains(&unused), "slot {unused} is unselected");
    }
    assert!(used.iter().all(|&slot| slot <= 36), "rows fit the table");
}

#[test]
fn the_cast_uses_the_spells_own_damage() {
    let Some(spells) = keeper_spells_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let spells = Table::parse(&spells).unwrap();

    // `CastSpell` writes the chosen pair into the shot's Data1: `+0xD0` for a
    // bare cast and `+0x114` when a creature is picked (Thunderbolt 200 against
    // 150). Heal's 16000/25000 is a positive health-modifying amount, refused
    // by the cast while the target is already at its level-scaled health;
    // `FUN_004a33f0` only ever passes `-Data1`, so the heal lands elsewhere.
    let expected = [
        ("Thunderbolt", 150, 200),
        ("Tremor", 5, 7),
        ("Inferno", 100, 125),
        ("Heal", 16000, 25000),
        ("OneShotReaper", 99, 0),
    ];
    for (name, power, targeted) in expected {
        let record = spells.record(index_of(&spells, name)).unwrap();
        assert_eq!(dword(record, 0xd0), power, "{name} power");
        assert_eq!(dword(record, 0x114), targeted, "{name} targeted power");
    }
}
