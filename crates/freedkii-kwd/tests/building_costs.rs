//! Pins the shipped trap and door gold costs to the constants the core
//! charges, so the tables and the code cannot drift apart.
//!
//! `Traps.kwd` holds a whole `u16` at `0x1F2`: 600 gas, 1500 boulder, 1000
//! sentry, 500 alarm, 6000 fireburst, 3000 lightning, 750 spike, 1500 freeze,
//! 750 fear, 300 trigger and 300 guard post. `Doors.kwd` holds
//! a health word at `0x22C` (ten times the port's hit points), a gold price at
//! `0x22E` and a repair word at `0x21C`.

use std::fs;
use std::path::PathBuf;

use freedkii_core::{DoorKind, RoomKind, TrapKind};
use freedkii_kwd::Table;

fn editor_file(name: &str) -> Option<Vec<u8>> {
    let root = std::env::var_os("DK2_DATA")?;
    let dir = PathBuf::from(root).join("editor");
    if !dir.is_dir() {
        return None;
    }
    fs::read(dir.join(name)).ok()
}

fn word(record: &[u8], offset: usize) -> u32 {
    u32::from(u16::from_le_bytes([record[offset], record[offset + 1]]))
}

#[test]
fn room_costs_match_the_core() {
    let Some(bytes) = editor_file("Rooms.kwd") else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // (1-based record id, core kind, shipped name)
    let rooms = [
        (1u32, RoomKind::Treasury, "Treasury"),
        (2, RoomKind::Lair, "Lair"),
        (4, RoomKind::Hatchery, "Hatchery"),
        (6, RoomKind::Library, "Library"),
        (7, RoomKind::TrainingRoom, "Training Room"),
        (8, RoomKind::WoodenBridge, "Wooden Bridge"),
        (9, RoomKind::GuardRoom, "Guard Room"),
        (10, RoomKind::Workshop, "Work Shop"),
        (11, RoomKind::Prison, "Prison"),
        (12, RoomKind::TortureChamber, "Torture Chamber"),
        (13, RoomKind::Temple, "Temple"),
        (14, RoomKind::Graveyard, "Graveyard"),
        (15, RoomKind::Casino, "Casino"),
        (16, RoomKind::CombatPit, "Combat Pit"),
        (17, RoomKind::StoneBridge, "Stone Bridge"),
    ];

    for (id, kind, name) in rooms {
        let index = id as usize - 1;
        assert_eq!(
            table.name(index).unwrap().trim(),
            name,
            "record {id} is {name}"
        );
        assert_eq!(kind.kwd_index(), id as u8, "{name} kwd id");
        assert_eq!(RoomKind::from_kwd_index(id), Some(kind), "{name} lookup");
        let record = table.record(index).unwrap();
        assert_eq!(
            word(record, 0x378),
            kind.cost(),
            "{name} gold cost per tile is the shipped 0x378 field"
        );
    }

    assert_eq!(table.count(), 23, "the table ships 23 room records");
}

#[test]
fn trap_costs_match_the_core() {
    let Some(bytes) = editor_file("Traps.kwd") else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // (1-based record id, core kind, shipped name)
    let traps = [
        (1u32, TrapKind::Gas, "Gas Trap"),
        (2, TrapKind::Boulder, "Boulder Trap"),
        (3, TrapKind::Sentry, "Sentry Trap"),
        (4, TrapKind::Alarm, "Alarm Trap"),
        (5, TrapKind::Fireburst, "Fireburst Trap"),
        (6, TrapKind::Lightning, "Lightning Trap"),
        (7, TrapKind::Freeze, "Freeze Trap"),
        (8, TrapKind::Fear, "Fear Trap"),
        (9, TrapKind::Trigger, "Trigger Trap"),
        (10, TrapKind::Spike, "Spike Trap"),
        (11, TrapKind::GuardPost, "Guard Post"),
    ];

    for (id, kind, name) in traps {
        let index = id as usize - 1;
        assert_eq!(
            table.name(index).unwrap().trim(),
            name,
            "record {id} is {name}"
        );
        assert_eq!(kind.kwd_index(), id as u8, "{name} kwd id");
        assert_eq!(
            TrapKind::from_kwd_index(id as u8),
            Some(kind),
            "{name} lookup"
        );
        let record = table.record(index).unwrap();
        assert_eq!(
            word(record, 0x1F2),
            kind.cost(),
            "{name} gold cost is the shipped 0x1F2 field"
        );
        assert_eq!(
            word(record, 0x1F0) as i32,
            kind.hp() * 10,
            "{name} health is the shipped tenths 0x1F0 field"
        );
        assert_eq!(
            u16::from(record[0x241]) as i32,
            kind.repair(),
            "{name} repair is the shipped 0x241 byte"
        );
        assert_eq!(
            word(record, 0x1F6) as u16,
            kind.ambient_effect(),
            "{name} ambient effect is the shipped 0x1F6 field"
        );
        assert_eq!(
            word(record, 0x1F8) as u16,
            kind.idle_sound(),
            "{name} idle sound is the shipped 0x1F8 field"
        );
        let period = u32::from_le_bytes([
            record[0x1D8],
            record[0x1D9],
            record[0x1DA],
            record[0x1DB],
        ]);
        assert_eq!(
            period,
            kind.ambient_period_turns(),
            "{name} ambient period is the shipped 0x1D8 field"
        );
    }

    assert_eq!(table.count(), 15, "the table ships 15 trap records");
}

#[test]
fn each_trap_names_its_own_shot() {
    let (Some(traps), Some(shots)) = (editor_file("Traps.kwd"), editor_file("Shots.kwd")) else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let traps = Table::parse(&traps).unwrap();
    let shots = Table::parse(&shots).unwrap();

    // `Traps.kwd` holds a shot id byte at `+0x20D`. The trap copier `0x566410`
    // moves it to definition `+0x2B5`, `0x4A0E56` stores it in the trap's
    // settings at `+0xBB`, and `0x49E400` spawns that `Shots.kwd` row through
    // `0x4ADC30`. The damage the core applies is the row's `+0x98`, the column
    // the shot impact reads.
    let traps_rows = [
        (1u32, TrapKind::Gas, "Gas Trap", "Gas Trap Cloud"),
        (2, TrapKind::Boulder, "Boulder Trap", "Boulder"),
        (3, TrapKind::Sentry, "Sentry Trap", "Cannon Ball"),
        (4, TrapKind::Alarm, "Alarm Trap", "Alarm"),
        (5, TrapKind::Fireburst, "Fireburst Trap", "Fireburst"),
        (6, TrapKind::Lightning, "Lightning Trap", "Lightning Trap Shot"),
        (7, TrapKind::Freeze, "Freeze Trap", "Freeze Trap Shot"),
        (8, TrapKind::Fear, "Fear Trap", "Fear"),
        (9, TrapKind::Trigger, "Trigger Trap", "Trigger Trap"),
        (10, TrapKind::Spike, "Spike Trap", "Spike"),
        (11, TrapKind::GuardPost, "Guard Post", ""),
    ];
    for (id, kind, name, shot_name_expected) in traps_rows {
        let record = traps.record(id as usize - 1).unwrap();
        let shipped = u32::from(record[0x20D]);
        assert_eq!(
            shipped,
            u32::from(kind.shot().unwrap_or(0)),
            "{name} shot byte is the shipped 0x20D field"
        );
        if let Some(shot) = kind.shot() {
            let row = shots.record(shot as usize - 1).unwrap();
            let damage = i32::from_le_bytes([row[0x98], row[0x99], row[0x9a], row[0x9b]]);
            assert_eq!(damage, kind.damage(), "{name} fires shot {shot}'s damage");
            // The row at the trap's shot id is spelled for the trap: the gas
            // trap fires `Gas Trap Cloud`, the sentry a `Cannon Ball`, and the
            // freeze trap a `Freeze Trap Shot`.
            let shot_name = shots.name(shot as usize - 1).unwrap().trim().to_owned();
            assert_eq!(
                shot_name, shot_name_expected,
                "{name} fires the row named for it (shot {shot})"
            );
        }
    }
}

#[test]
fn door_costs_match_the_core() {
    let Some(bytes) = editor_file("Doors.kwd") else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    let doors = [
        (1u32, DoorKind::Wooden, "Wooden Door"),
        (2, DoorKind::Steel, "Steel Door"),
        (3, DoorKind::Braced, "Braced Door"),
        (4, DoorKind::Magic, "Magic Door"),
        (5, DoorKind::Secret, "Secret Door"),
        (6, DoorKind::Barricade, "Barricade"),
        (7, DoorKind::HeroBarricade, "Hero Barricade"),
        (8, DoorKind::HeroPortcullis, "Hero Portcullis"),
    ];

    for (id, kind, name) in doors {
        let index = id as usize - 1;
        assert_eq!(
            table.name(index).unwrap().trim(),
            name,
            "record {id} is {name}"
        );
        assert_eq!(kind.kwd_index(), id as u8, "{name} kwd id");
        let buildable = id <= 6;
        assert_eq!(
            DoorKind::from_kwd_index(id as u8),
            buildable.then_some(kind),
            "{name} lookup, buildable rows only"
        );
        let record = table.record(index).unwrap();
        // The `u16` at `0x22C` is health, ten times the port's hit points (the
        // engine's `0x560E92` copies it into a definition slot's `+0x91`, the
        // maximum health the thing constructor reads). The price is the next
        // word, at `0x22E`; the repair rate is at `0x21C`.
        let shipped_hp = u16::from_le_bytes([record[0x22C], record[0x22D]]);
        let price = u16::from_le_bytes([record[0x22E], record[0x22F]]);
        let repair = u16::from_le_bytes([record[0x21C], record[0x21D]]);
        assert_eq!(price as u32, kind.cost(), "{name} gold cost at 0x22E");
        assert_eq!(shipped_hp as i32, kind.hp() * 10, "{name} health at 0x22C");
        assert_eq!(repair as i32, kind.repair(), "{name} repair at 0x21C");
    }

    assert_eq!(table.count(), 8, "the table ships 8 door records");
}

#[test]
fn the_magic_door_fires_the_door_fireball() {
    let (Some(doors), Some(traps), Some(shots)) = (
        editor_file("Doors.kwd"),
        editor_file("Traps.kwd"),
        editor_file("Shots.kwd"),
    ) else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let doors = Table::parse(&doors).unwrap();
    let traps = Table::parse(&traps).unwrap();
    let shots = Table::parse(&shots).unwrap();

    // `Doors.kwd +0x227` is 0 for every door but the magic one, which holds
    // 12; the door copier moves it to definition `+0x29B`, the thing builder
    // stores it at `+0xB0`, and the retaliation fetches that settings record
    // and spawns the shot at its `+0xBB`.
    for (id, expected) in [(1u32, 0u8), (2, 0), (3, 0), (4, 12), (5, 0), (6, 0), (7, 0), (8, 0)] {
        let record = doors.record(id as usize - 1).unwrap();
        assert_eq!(
            record[0x227], expected,
            "door {id} settings id is the shipped 0x227 field"
        );
    }

    // Record 12 of the trap table is the magic door itself, and its `+0x20D`
    // shot is `Door Fireball`, whose `+0x98` the core charges.
    let settings = traps.record(11).unwrap();
    assert_eq!(traps.name(11).unwrap().trim(), "Magic Door");
    assert_eq!(settings[0x20D], 57, "the magic door's shot id");
    let shot = shots.record(56).unwrap();
    assert_eq!(shots.name(56).unwrap().trim(), "Door Fireball");
    let damage = i32::from_le_bytes([shot[0x98], shot[0x99], shot[0x9a], shot[0x9b]]);
    assert_eq!(damage, freedkii_core::MAGIC_DOOR_DAMAGE);
}
