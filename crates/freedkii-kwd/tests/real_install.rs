//! Checks against the real `Data/editor` tables of an installed copy.
//!
//! Every assertion here is a fact measured from the shipped files, so these
//! tests fail if the reader's understanding of the format drifts.

use std::fs;
use std::path::PathBuf;

use freedkii_kwd::{Table, NON_TABLE, TABLES};

fn editor_dir() -> Option<PathBuf> {
    let root = std::env::var_os("DK2_DATA")?;
    let dir = PathBuf::from(root).join("editor");
    dir.is_dir().then_some(dir)
}

#[test]
fn retail_tables_parse_with_known_counts() {
    let Some(dir) = editor_dir() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };

    // count, stride, first name — all measured from the shipped tables.
    let expected: [(&str, u32, u32, &str); 11] = [
        ("Creatures.kwd", 44, 5449, "Imp"),
        ("CreatureSpells.kwd", 39, 266, "Warlock Fireball"),
        ("Doors.kwd", 8, 616, "Wooden Door"),
        ("KeeperSpells.kwd", 13, 406, "Sight Of Evil"),
        ("Rooms.kwd", 23, 1055, "Treasury"),
        ("Shots.kwd", 60, 239, "Fireball"),
        ("Traps.kwd", 15, 579, "Gas Trap"),
        ("Objects.kwd", 137, 894, "Gold"),
        ("Terrain.kwd", 38, 552, "Impenetrable Rock"),
        ("EffectElements.kwd", 572, 182, "Cloud"),
        ("Effects.kwd", 363, 246, "Explosion"),
    ];

    for (name, count, stride, first) in expected {
        let bytes = fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let table = Table::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(table.count(), count, "{name} count");
        assert_eq!(table.stride(), stride, "{name} stride");
        assert_eq!(table.name(0).unwrap(), first, "{name} first record");
        assert!(
            table.validate().is_empty(),
            "{name} has records without a readable name"
        );
    }
}

#[test]
fn doors_name_their_own_mesh_stems() {
    let Some(dir) = editor_dir() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };

    let bytes = fs::read(dir.join("Doors.kwd")).unwrap();
    let table = Table::parse(&bytes).unwrap();
    // The shipped rows pair each door with its own opening and closing mesh;
    // the barricades are fences and name none.
    let expected = [
        ("Wooden Door", Some(("DoorA-Open", "DoorA-Close"))),
        ("Steel Door", Some(("DoorD-Open", "DoorD-Close"))),
        ("Braced Door", Some(("DoorB-Open", "DoorB-Close"))),
        ("Magic Door", Some(("DoorC-Open", "DoorC-Close"))),
        ("Secret Door", Some(("DoorF-Open", "DoorF-Close"))),
        ("Barricade", None),
        ("Hero Barricade", None),
        ("Hero Portcullis", Some(("heroport_open", "heroport_close"))),
    ];
    for (row, (name, meshes)) in expected.iter().enumerate() {
        assert_eq!(table.name(row).unwrap(), *name, "row {row}");
        assert_eq!(table.door_meshes(row), *meshes, "row {row} meshes");
    }
}

#[test]
fn room_records_carry_their_shipped_costs_and_script_names() {
    let Some(dir) = editor_dir() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };

    // `0x5642d0` copies a `Rooms.kwd` record (`ebx`) into the runtime room
    // object (`ebp`). The `u16` at record `+0x378` lands at object `+0x44c`,
    // which is the tile cost the build code reads; `+0x3a2` is the 32-byte
    // script type name, and `+0x392` is the row's own 1-based number. The
    // values below are the shipped ones, so a drift in any of the three
    // offsets fails this test.
    const TILE_COST: usize = 0x378;
    const SCRIPT_NAME: usize = 0x3a2;
    const ROW_ID: usize = 0x392;

    let expected: [(&str, u16, &str); 23] = [
        ("Treasury", 200, "ROOM_TREASURE"),
        ("Lair", 300, "ROOM_LAIR"),
        ("Portal", 0, "ROOM_PORTAL"),
        ("Hatchery", 300, "ROOM_HATCHERY"),
        ("Dungeon Heart", 0, "ROOM_DUNGEON_HEART"),
        ("Library", 600, "ROOM_LIBRARY"),
        ("Training Room", 500, "ROOM_TRAINING"),
        ("Wooden Bridge", 200, "ROOM_BRIDGE"),
        ("Guard Room", 600, "ROOM_GUARD_POST"),
        ("Work Shop", 600, "ROOM_WORKSHOP"),
        ("Prison", 750, "ROOM_PRISON"),
        ("Torture Chamber", 1500, "ROOM_TORTURE"),
        ("Temple", 3000, "ROOM_TEMPLE"),
        ("Graveyard", 2000, "ROOM_GRAVEYARD"),
        ("Casino", 750, "ROOM_CASINO"),
        ("Combat Pit", 750, "ROOM_PIT"),
        ("Stone Bridge", 500, "ROOM_BRIDGE"),
        ("Hero Gate", 0, "ROOM_HERO_GATE"),
        ("Hero Gate [ Tile ]", 0, "ROOM_HERO_GATE_BIRDLESS"),
        ("Hero Gate [ 2x2 ]", 0, "ROOM_HERO_GATE_BIRDLESS"),
        ("Hero Gate [ FrontEnd ]", 600, "ROOM_HERO_GATE"),
        ("Hero Stone Bridge", 200, "ROOM_BRIDGE"),
        ("Hero Gate [ 3x1 ]", 0, "ROOM_HERO_GATE_BIRDLESS"),
    ];

    let bytes = fs::read(dir.join("Rooms.kwd")).unwrap();
    let rooms = Table::parse(&bytes).unwrap();
    assert_eq!(rooms.count() as usize, expected.len());
    for (row, (name, cost, script)) in expected.iter().enumerate() {
        assert_eq!(rooms.name(row).unwrap(), *name, "row {row} name");
        let record = rooms.record(row).unwrap();
        let stored = u16::from_le_bytes([record[TILE_COST], record[TILE_COST + 1]]);
        assert_eq!(stored, *cost, "{name} tile cost");
        assert_eq!(
            rooms.string_field(row, SCRIPT_NAME),
            Some(*script),
            "{name} script type name"
        );
        assert_eq!(
            rooms.u8_field(row, ROW_ID),
            Some(row as u8 + 1),
            "{name} row id"
        );
    }
}

#[test]
fn terrain_rows_carry_the_shipped_tile_mana_rate() {
    let Some(dir) = editor_dir() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };

    // `0x565020` copies a `Terrain.kwd` record (`ebx`) into the runtime terrain
    // definition (`ebp`), taking the `u16` at `+0x19c` to `+0x254` of the
    // definition. `0x4eb330` merges that definition into the tile-type table
    // entry at `+0x187`, and the ownership change `0x44e4e0` adds the signed
    // word to the new owner's `ManaGainPerSecond` (`player+0xfe6`) and takes
    // it back from the old owner. Only three shipped rows are non-zero, which
    // is what makes the field identifiable at all: the two claimed-path rows
    // pay one and the claimed vault pays a hundred.
    const TILE_MANA: usize = 0x19c;

    let bytes = fs::read(dir.join("Terrain.kwd")).unwrap();
    let terrain = Table::parse(&bytes).unwrap();
    assert_eq!(terrain.count(), 38);

    let names = terrain.names();
    for (name, rate) in [("Claimed Path", 1u16), ("Reinforced Wall", 1), ("Claimed Vault", 100)] {
        let row = names
            .iter()
            .position(|candidate| *candidate == name)
            .unwrap_or_else(|| panic!("{name} row is missing"));
        assert_eq!(terrain.u16_field(row, TILE_MANA), Some(rate), "{name}");
    }

    let paying: Vec<(&str, u16)> = names
        .iter()
        .enumerate()
        .filter_map(|(row, name)| {
            let rate = terrain.u16_field(row, TILE_MANA)?;
            (rate != 0).then_some((*name, rate))
        })
        .collect();
    assert_eq!(
        paying.len(),
        3,
        "only the vault and the two claimed-wall rows pay mana: {paying:?}"
    );
}

#[test]
fn every_listed_table_exists_and_matches_its_kind() {
    let Some(dir) = editor_dir() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };

    for (file, _) in TABLES {
        let path = dir.join(file);
        assert!(path.is_file(), "{file} is listed but missing");
        let bytes = fs::read(&path).unwrap();
        let table = Table::parse(&bytes).unwrap_or_else(|e| panic!("{file}: {e:?}"));
        assert!(table.count() > 0, "{file} has no records");
    }

    // The global-variable file is not fixed-stride and must not be accepted.
    let bytes = fs::read(dir.join(NON_TABLE)).unwrap();
    assert!(
        Table::parse(&bytes).is_err(),
        "{NON_TABLE} must be rejected, not mis-parsed"
    );
}

#[test]
fn known_record_names_are_at_known_indexes() {
    let Some(dir) = editor_dir() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };

    let creatures = fs::read(dir.join("Creatures.kwd")).unwrap();
    let creatures = Table::parse(&creatures).unwrap();
    assert_eq!(creatures.name(0).unwrap(), "Imp");
    assert_eq!(creatures.name(1).unwrap(), "Prince Tristran");
    assert_eq!(creatures.name(9).unwrap(), "Troll");

    let spells = fs::read(dir.join("KeeperSpells.kwd")).unwrap();
    let spells = Table::parse(&spells).unwrap();
    assert_eq!(spells.name(0).unwrap(), "Sight Of Evil");
    assert_eq!(spells.name(1).unwrap(), "Possession");
    assert_eq!(spells.name(2).unwrap(), "Call To Arms");
    assert_eq!(spells.name(3).unwrap(), "Create Imp");

    let rooms = fs::read(dir.join("Rooms.kwd")).unwrap();
    let rooms = Table::parse(&rooms).unwrap();
    assert_eq!(rooms.name(0).unwrap(), "Treasury");
}

#[test]
fn creature_spells_carry_their_shot_type_at_0xe7() {
    let Some(dir) = editor_dir() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };

    // `FUN_005608a0` copies a row's id byte `+0xE6` to the 0x15A-byte loader
    // object's `+0x136` and the byte after it, `+0xE7`, to `+0x137`;
    // `FUN_004ec440` moves `+0x137` into the runtime spell record's `+0x44`,
    // the Shot Type `0x490550` reads. So the shot type is the column directly
    // behind the spell id, not a field of the runtime record's own making.
    let bytes = fs::read(dir.join("CreatureSpells.kwd")).unwrap();
    let table = Table::parse(&bytes).unwrap();
    const SHOT_TYPE: usize = 0xE7;
    const SPELL_ID: usize = 0xE6;

    let expected = [
        1, 16, 8, 30, 3, 23, 35, 38, 18, 42, 37, 12, 6, 53, 9, 7, 22, 11, 43, 40, 41, 54, 36, 12,
        1, 1, 16, 56, 8, 35, 37, 53, 22, 30, 16, 0, 6, 52, 47,
    ];
    assert_eq!(expected.len(), table.count() as usize);
    for (row, shot) in expected.iter().enumerate() {
        assert_eq!(
            table.u8_field(row, SPELL_ID),
            Some(row as u8 + 1),
            "row {row} spell id"
        );
        assert_eq!(
            table.u8_field(row, SHOT_TYPE),
            Some(*shot),
            "row {row} shot type"
        );
    }

    // The one shipped row without a shot is the Imp's Teleport, the spell the
    // cast handler refuses at `0x49062d` with "Creature Spell %d has no Shot
    // Type associated". Every spell the port gives a caster carries one.
    let without: Vec<&str> = (0..table.count() as usize)
        .filter(|row| table.u8_field(*row, SHOT_TYPE) == Some(0))
        .map(|row| table.name(row).unwrap())
        .collect();
    assert_eq!(without, ["Imp Teleport"]);
}
