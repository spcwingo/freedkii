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
    }

    assert_eq!(table.count(), 15, "the table ships 15 trap records");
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
