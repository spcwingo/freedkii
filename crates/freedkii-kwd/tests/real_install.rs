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
