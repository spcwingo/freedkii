//! Pins the shipped keeper-spell mana costs to the constants the core charges.
//!
//! `KeeperSpells.kwd` holds an `i32` mana price at `0x11C`. The one shipped
//! row that reads zero is `OneShotReaper`: the original never offers it, and
//! FreeDKII keeps it playable at its own price rather than free.

use std::fs;
use std::path::PathBuf;

use freedkii_core::Spell;
use freedkii_kwd::Table;

fn editor_file(name: &str) -> Option<Vec<u8>> {
    let root = std::env::var_os("DK2_DATA")?;
    let dir = PathBuf::from(root).join("editor");
    if !dir.is_dir() {
        return None;
    }
    fs::read(dir.join(name)).ok()
}

#[test]
fn spell_costs_match_the_core() {
    let Some(bytes) = editor_file("KeeperSpells.kwd") else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // (0-based record, core spell, shipped name)
    let spells = [
        (0usize, Spell::SightOfEvil, "Sight Of Evil"),
        (2, Spell::CallToArms, "Call To Arms"),
        (4, Spell::SummonHorny, "Summon Horny"),
        (5, Spell::Thunderbolt, "Thunderbolt"),
        (6, Spell::Turncoat, "Turncoat"),
        (7, Spell::Tremor, "Tremor"),
        (8, Spell::Inferno, "Inferno"),
        (9, Spell::Heal, "Heal"),
        (10, Spell::Chicken, "Chicken"),
        (11, Spell::CreateGold, "Create Gold"),
    ];

    for (index, spell, name) in spells {
        assert_eq!(
            table.name(index).unwrap().trim(),
            name,
            "record {index} is {name}"
        );
        assert_eq!(
            Spell::from_kwd_index(index as u8 + 1),
            Some(spell),
            "{name} lookup is one-based"
        );
        let record = table.record(index).unwrap();
        let cost = i32::from_le_bytes([record[0x11C], record[0x11D], record[0x11E], record[0x11F]]);
        assert_eq!(
            u32::try_from(cost).unwrap(),
            spell.cost(),
            "{name} mana cost is the shipped 0x11C field"
        );
    }

    // The original never offers OneShotReaper, so its shipped price is zero
    // while FreeDKII keeps it playable at its own.
    let reaper = table.record(12).unwrap();
    assert_eq!(
        i32::from_le_bytes([reaper[0x11C], reaper[0x11D], reaper[0x11E], reaper[0x11F],]),
        0
    );
    assert_eq!(table.name(12).unwrap().trim(), "OneShotReaper");
    assert_ne!(Spell::OneShotReaper.cost(), 0);

    assert_eq!(table.count(), 13, "the table ships 13 spell records");
}
