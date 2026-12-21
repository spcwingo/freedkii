//! Pins the shipped `Creatures.kwd` stat fields to the constants the core
//! simulates with, so the table and the code cannot drift apart.
//!
//! Health (`0x0F0C`) and melee damage (`0x0F14`) are `u16` fixed-point tenths;
//! payday wage (`0x0F1C`) is a whole `u16`. The core keeps the published whole
//! numbers, so a stored 66.6 (the game's truncation of 67) rounds back to 67.
//! The research skill at `0x0F08` is a `u16` the game divides by the level's
//! cadence word (`+0x1182`, 4 in all 56 shipped levels) with a floor of 1.
//! `0x0F18` is the mana a creature gives its owner on each tick of the routine
//! at `0x476600`, level-scaled by row 10 of the stat grid; every row holds 250.
//! `0x0F06` is the training rate in tenths of the guide's `EPs/sec (Train)`
//! column, `0x0F0A` the manufacturing rate, `0x0F0E` the health a chicken heals.

use std::fs;
use std::path::PathBuf;

use freedkii_core::{
    creature_record_action_script, creature_record_owner_change_group,
    creature_record_room_space, creature_record_torture_damage,
    creature_record_torture_timer_delta, creature_record_torture_threshold,
    creature_record_turn_rate, CreatureKind, HeroKind, MANA_PER_CREATURE,
};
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
        assert_eq!(
            word(record, 0x0F18),
            MANA_PER_CREATURE as i32,
            "{name} mana contribution"
        );
        assert_eq!(
            record[0x0F4E],
            kind.hunger_step(),
            "{name} hunger step"
        );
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
fn torture_columns_match_the_core() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();
    assert_eq!(table.count(), 44);
    for index in 0..table.count() as usize {
        let id = index as u8 + 1;
        let record = table.record(index).unwrap();
        let delta = i32::from(i16::from_le_bytes([
            record[0x107f],
            record[0x1080],
        ]));
        assert_eq!(
            creature_record_torture_damage(id),
            Some(delta),
            "record {id} torture health delta"
        );
        let timer = i32::from(i16::from_le_bytes([
            record[0x1081],
            record[0x1082],
        ]));
        assert_eq!(
            creature_record_torture_timer_delta(id),
            Some(timer),
            "record {id} torture timer delta"
        );
        let raw = i32::from_le_bytes([
            record[0xef4],
            record[0xef5],
            record[0xef6],
            record[0xef7],
        ]);
        assert_eq!(
            creature_record_torture_threshold(id, 4),
            Some((raw * 4) >> 12),
            "record {id} torture threshold"
        );
        assert_eq!(
            creature_record_room_space(id),
            Some(u32::from(record[0xf4d])),
            "record {id} room space"
        );
        assert_eq!(
            creature_record_owner_change_group(id),
            Some(record[0xf02]),
            "record {id} owner-change group"
        );
    }
}

#[test]
fn creature_action_scripts_and_turn_rates_match_the_core() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();
    assert_eq!(table.count(), 44);
    let mut masks = Vec::new();
    for index in 0..table.count() as usize {
        let id = index as u8 + 1;
        let record = table.record(index).unwrap();
        let raw = word(record, 0xF20) as u32;
        let rate = if raw == 0 { 0 } else { (raw / 4).max(1) };
        assert_eq!(
            creature_record_turn_rate(id),
            Some(rate),
            "record {id} turn rate"
        );
        let mut mask = 0u64;
        for action in 1..=0x24u8 {
            let shipped = table
                .creature_action_script_present(index, action as usize)
                .unwrap();
            let core = creature_record_action_script(id, action);
            assert_eq!(core, shipped, "record {id} action {action:#x}");
            if core {
                mask |= 1u64 << action;
            }
        }
        assert_eq!(table.creature_action_name(index, 0), None);
        assert_eq!(table.creature_action_name(index, 0x25), None);
        masks.push(mask);
    }
    // Imp has no Getup? No: its Dance slot 0x1c is empty, while the Bile
    // Demon's 0x1c is present. Both carry action 8 (Happy).
    assert_eq!(masks[0], 0x189383fb2);
    assert_eq!(masks[2], 0x0dffb3ffa);
    assert_eq!(table.creature_action_name(0, 8), Some("Imp_Happy"));
    assert_eq!(table.creature_action_type(0, 8), Some(6));
    assert_eq!(CreatureKind::Imp.has_action_script(0x1c), false);
    assert_eq!(CreatureKind::BileDemon.has_action_script(0x1c), true);
    assert_eq!(CreatureKind::Imp.turn_rate(), 1024);
    assert_eq!(CreatureKind::BileDemon.turn_rate(), 170);
    assert_eq!(
        HeroKind::Thief.turn_rate(),
        creature_record_turn_rate(HeroKind::Thief.kwd_index()).unwrap()
    );
    assert!(!creature_record_action_script(0, 1));
    assert!(!creature_record_action_script(45, 1));
    assert!(!creature_record_action_script(1, 0));
    assert!(!creature_record_action_script(1, 0x25));
}

#[test]
fn the_threat_column_is_the_only_one_the_published_tables_agree_on() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();
    let bile = table.record(2).unwrap();
    let black = table.record(21).unwrap();

    // The DK2 stat tables printed at the time quote a Threat of 120 for the
    // Bile Demon and 213 for the Black Knight. Exactly one column of the
    // record holds both numbers, so `+0xF12` is threat:
    let mut matches = Vec::new();
    for offset in (0..bile.len() - 1).step_by(2) {
        if word(bile, offset) == 120 && word(black, offset) == 213 {
            matches.push(offset);
        }
    }
    assert_eq!(matches, vec![0x0F12], "only the threat column agrees");

    // And it is the ladder those tables describe: the Imp threatens least and
    // the Horned Reaper most, with the Dark Angel above the Black Knight.
    let threat = |index: usize| word(table.record(index).unwrap(), 0x0F12);
    assert_eq!(threat(0), 2, "Imp");
    assert_eq!(threat(2), 120, "Bile Demon");
    assert_eq!(threat(21), 213, "Black Knight");
    assert_eq!(threat(22), 280, "Dark Angel");
    assert_eq!(threat(26), 560, "Horny");
    let keeper = [0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 21, 22, 26];
    let lowest = keeper.iter().map(|&i| threat(i)).min().unwrap();
    let highest = keeper.iter().map(|&i| threat(i)).max().unwrap();
    assert_eq!((lowest, highest), (threat(0), threat(26)));
}

#[test]
fn the_fear_column_is_the_threshold_the_panic_check_reads() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();
    let imp = table.record(0).unwrap();
    let bile = table.record(2).unwrap();
    let skeleton = table.record(8).unwrap();

    // `FUN_0045df40` compares a creature's accumulated dread with this column
    // scaled to its level, so the column is fear. The triple (Imp 5, Bile
    // Demon 300, Skeleton 30000) holds at exactly one even offset of the
    // 5449-byte record:
    let mut matches = Vec::new();
    for offset in (0..imp.len() - 1).step_by(2) {
        if word(imp, offset) == 5 && word(bile, offset) == 300 && word(skeleton, offset) == 30000 {
            matches.push(offset);
        }
    }
    assert_eq!(matches, vec![0x0F10], "only the fear column agrees");

    // The Imp is the most easily frightened and the bosses the least, and the
    // two skeletons alone sit at the maximum the executable can be given.
    let fear = |index: usize| word(table.record(index).unwrap(), 0x0F10);
    assert_eq!(fear(0), 5, "Imp");
    assert_eq!(fear(2), 300, "Bile Demon");
    assert_eq!(fear(20), 1400, "King Reginald");
    assert_eq!(fear(26), 1400, "Horny");
    assert_eq!(
        (fear(8), fear(36)),
        (30000, 30000),
        "Skeleton and Unique Skeleton"
    );
    let all: Vec<i32> = (0..table.count() as usize).map(fear).collect();
    assert_eq!(all.iter().min(), Some(&5), "the Imp is the floor");
    assert_eq!(
        all.iter().max(),
        Some(&30000),
        "the skeletons are the ceiling"
    );
}

#[test]
fn the_mana_contribution_column_is_the_only_one_at_250_in_every_row() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // The row filler moves `+0xF18` to settings `+0x1308` (`0x55f3ec`,
    // `0x55f3f9`) and `0x48b1e0`..`0x48b1ee` copies it to definition `+0x6a2`,
    // which the tick at `0x476600` pays to the owner player's mana.
    for index in 0..table.count() as usize {
        assert_eq!(
            word(table.record(index).unwrap(), 0x0F18),
            250,
            "record {index} mana contribution"
        );
    }

    // No other even offset of the 5449-byte record holds 250 in all 44 rows.
    let len = table.record(0).unwrap().len();
    let mut matches = Vec::new();
    for offset in (0..len - 1).step_by(2) {
        if (0..table.count() as usize)
            .all(|index| word(table.record(index).unwrap(), offset) == 250)
        {
            matches.push(offset);
        }
    }
    assert_eq!(
        matches,
        vec![0x0F18],
        "only the mana column is a constant 250"
    );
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

#[test]
fn the_hunger_step_column_is_the_one_the_hunger_tick_adds() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // `0x55f358` reads record `+0xF4E` and `0x55f364` stores it in settings
    // `+0x133e`; `0x48a465`..`0x48a46b` then copies that byte to definition
    // `+0x66d`. One hunger period adds the definition byte to the behaviour's
    // `HungerNeed` counter (`0x472c05`..`0x472c0d`), the hungry check compares
    // the counter with the same level-scaled byte (`0x45415a`), and action 29
    // `Make Hungry` adds one step through `FUN_00472a10` (`0x492097`).
    let column = |offset: usize| -> Vec<u8> {
        (0..table.count() as usize)
            .map(|index| table.record(index).unwrap()[offset])
            .collect()
    };
    let step = column(0x0F4E);

    // No other byte of the 5449-byte record repeats this column across all 44
    // creatures.
    let len = table.record(0).unwrap().len();
    let matches: Vec<usize> = (0..len).filter(|&offset| column(offset) == step).collect();
    assert_eq!(matches, vec![0x0F4E], "only +0xF4E holds the hunger step");

    // Zero switches the hunger check off: the Imp, the undead and the Stone
    // Knight. The Bile Demon, the Giant and the Unique Bile Demon sit at 5.
    let mut histogram = [0usize; 6];
    for value in &step {
        histogram[*value as usize] += 1;
    }
    assert_eq!(histogram, [8, 9, 17, 7, 0, 3], "shipped hunger steps");

    let named = |index: usize, name: &str| {
        assert_eq!(table.name(index).unwrap().trim(), name);
        step[index]
    };
    assert_eq!(named(0, "Imp"), 0);
    assert_eq!(named(7, "Vampire"), 0);
    assert_eq!(named(8, "Skeleton"), 0);
    assert_eq!(named(26, "Horny"), 0);
    assert_eq!(named(27, "Stone Knight"), 0);
    assert_eq!(named(9, "Troll"), 3);
    assert_eq!(named(2, "Bile Demon"), 5);
    assert_eq!(named(14, "Giant"), 5);
    assert_eq!(named(40, "Unique Bile Demon"), 5);
}

#[test]
fn the_health_a_chicken_restores_is_the_guide_column() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // `0x55f227` reads record `+0xF0E` and `0x55f234` stores it in settings
    // `+0x12fe` behind flag `+0x130`; `0x48a251`..`0x48a258` then copies it to
    // definition `+0x694`. Every eating path heals by that word, capped by the
    // missing health and next to a hunger subtraction: `0x4518c1`, `0x451ad7`,
    // `0x454764` and `0x5086c4` all hand it to `FUN_004a98b0(amount, tile, 0)`.
    // The Prima guide prints this column as `Health/Chicken`, "how much Health
    // the creature gains from each chicken it consumes", at two significant
    // figures, and marks `-` for the creatures that never eat.
    let guide = [
        (1u32, "Imp", 0),
        (2, "Prince Tristran", 50),
        (3, "Bile Demon", 20),
        (4, "Mistress", 25),
        (5, "Warlock", 13),
        (6, "Dark Elf", 25),
        (7, "Goblin", 38),
        (8, "Vampire", 0),
        (9, "Skeleton", 0),
        (10, "Troll", 8),
        (11, "Salamander", 38),
        (12, "Firefly", 0),
        (13, "Knight", 50),
        (14, "Dwarf", 25),
        (15, "Giant", 20),
        (16, "Wizard", 19),
        (17, "Elven Archer", 25),
        (18, "Thief", 19),
        (19, "Monk", 19),
        (20, "Fairy", 38),
        (21, "King Reginald", 50),
        (22, "Black Knight", 50),
        (23, "Dark Angel", 38),
        (24, "Rogue", 21),
        (25, "Guard", 38),
        (26, "Prince Felix", 50),
        (27, "Horny", 0),
        (28, "Stone Knight", 0),
        (29, "Lord Of The Land", 50),
        (30, "Royal Guard", 50),
        (31, "Prince Balder", 50),
    ];
    let column = |offset: usize| -> Vec<i32> {
        (0..table.count() as usize)
            .map(|index| word(table.record(index).unwrap(), offset))
            .collect()
    };
    let per_chicken = column(0x0F0E);

    // The guide rounds to two significant figures; the record keeps exact
    // tenths, so 38 is 375, 21 is 206, 8 is 83 and 19 is 188.
    for &(id, name, guide_value) in &guide {
        let index = id as usize - 1;
        assert_eq!(table.name(index).unwrap().trim(), name, "record {id}");
        let stored = per_chicken[index];
        if guide_value == 0 {
            assert_eq!(stored, 0, "{name} stores no heal per chicken");
        } else {
            assert!(
                (stored - guide_value * 10).abs() <= 5,
                "{name}: guide {guide_value}/chicken, record {stored}"
            );
        }
    }

    // No other even offset of the 5449-byte record reproduces the 31 values.
    let len = table.record(0).unwrap().len();
    let matches: Vec<usize> = (0..len - 1)
        .step_by(2)
        .filter(|&offset| {
            let other = column(offset);
            guide.iter().all(|&(id, _, guide_value)| {
                let stored = other[id as usize - 1];
                if guide_value == 0 {
                    stored == 0
                } else {
                    (stored - guide_value * 10).abs() <= 5
                }
            })
        })
        .collect();
    assert_eq!(matches, vec![0x0F0E], "only +0xF0E is Health/Chicken");

    // Nine rows gain nothing from a chicken: the Imp, the Firefly, the undead
    // and the Stone Knight, plus the three unique variants of the undead.
    let mut histogram = std::collections::BTreeMap::new();
    for value in &per_chicken {
        *histogram.entry(*value).or_insert(0usize) += 1;
    }
    assert_eq!(
        histogram.into_iter().collect::<Vec<_>>(),
        vec![
            (0, 9),
            (83, 2),
            (125, 2),
            (188, 3),
            (200, 3),
            (206, 2),
            (250, 6),
            (375, 8),
            (500, 9)
        ],
        "shipped heals per chicken"
    );

    let named = |index: usize, name: &str| {
        assert_eq!(table.name(index).unwrap().trim(), name);
        per_chicken[index]
    };
    assert_eq!(named(2, "Bile Demon"), 200);
    assert_eq!(named(12, "Knight"), 500);
    assert_eq!(named(22, "Dark Angel"), 375);
    assert_eq!(named(9, "Troll"), 83);
    assert_eq!(named(0, "Imp"), 0);
    assert_eq!(named(7, "Vampire"), 0);
    assert_eq!(named(26, "Horny"), 0);
}

#[test]
fn the_manufacturing_rate_is_the_guide_mp_column_times_ten() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // `0x55f49e`..`0x55f4ab` reads record `+0xF0A` into settings `+0x12fa`
    // behind flag `+0x128`; `0x48b648`..`0x48b667` divides it by the level
    // cadence and writes definition `+0x6bd`. The workshop tick `0x475e50`
    // reads that word, scales it by level row 6 and hands it to
    // `FUN_004b9560`, which adds it to the room's point word. The guide's
    // `MPs/sec` column lists five of the eight nonzero rows, their stored
    // value divided by ten.
    let column = |offset: usize| -> Vec<i32> {
        (0..table.count() as usize)
            .map(|index| word(table.record(index).unwrap(), offset))
            .collect()
    };
    let rate = column(0x0F0A);

    let manufacturers = [
        (3u32, "Bile Demon", 5),
        (10, "Troll", 6),
        (15, "Giant", 15),
        (25, "Guard", 3),
        (20, "Fairy", 2),
    ];
    for &(id, name, guide) in &manufacturers {
        let index = id as usize - 1;
        assert_eq!(table.name(index).unwrap().trim(), name, "record {id}");
        assert_eq!(rate[index], guide * 10, "{name}: stored manufacturing rate");
    }

    let nonzero: Vec<(String, i32)> = rate
        .iter()
        .enumerate()
        .filter(|(_, value)| **value != 0)
        .map(|(index, value)| (table.name(index).unwrap().trim().to_string(), *value))
        .collect();
    assert_eq!(
        nonzero,
        vec![
            ("Bile Demon".to_string(), 50),
            ("Troll".to_string(), 60),
            ("Giant".to_string(), 150),
            ("Fairy".to_string(), 20),
            ("Guard".to_string(), 30),
            ("Stone Knight".to_string(), 70),
            ("Unique Troll".to_string(), 120),
            ("Unique Bile Demon".to_string(), 150),
        ],
        "the rows the workshop tick can read a rate from"
    );
    assert_eq!(rate.iter().filter(|value| **value == 0).count(), 36);
}

#[test]
fn the_training_rate_is_the_guide_train_column_times_ten() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // `0x55f476` reads record `+0xF06`, `0x55f47d` raises settings flag
    // `+0x120` and `0x55f483` stores it at `+0x12f6`; `0x48b5d8`..`0x48b603`
    // divides it by the level cadence (4), floors a nonzero source at 1 and
    // writes definition `+0x6b9`. The training tick `0x475f90` scales that
    // word by level row 16 and stops once the creature reaches variable 126's
    // level (4, `TRAINING_ROOM_MAX_EXPERIENCE_LEVEL`). The Prima guide prints
    // this record word divided by ten.
    let rate: Vec<i32> = (0..table.count() as usize)
        .map(|index| word(table.record(index).unwrap(), 0x0F06))
        .collect();

    // Every row the guide prints as 2, 3 or 4.
    let exact = [
        (0usize, "Imp", 3),
        (2, "Bile Demon", 2),
        (3, "Mistress", 2),
        (4, "Warlock", 3),
        (5, "Dark Elf", 3),
        (6, "Goblin", 4),
        (7, "Vampire", 3),
        (8, "Skeleton", 4),
        (9, "Troll", 3),
        (10, "Salamander", 4),
        (11, "Firefly", 4),
        (12, "Knight", 2),
        (13, "Dwarf", 4),
        (14, "Giant", 3),
        (15, "Wizard", 3),
        (16, "Elven Archer", 3),
        (17, "Thief", 3),
        (18, "Monk", 3),
        (19, "Fairy", 3),
        (21, "Black Knight", 2),
        (22, "Dark Angel", 2),
        (23, "Rogue", 3),
        (24, "Guard", 3),
        (29, "Royal Guard", 2),
    ];
    for &(index, name, guide) in &exact {
        assert_eq!(table.name(index).unwrap().trim(), name, "record {index}");
        assert_eq!(rate[index], guide * 10, "{name}: stored training rate");
    }

    // The princes, the Lord of the Land and Horny carry 15 where the guide
    // rounds 1.5 up to 2 or prints "-"; the Stone Knight and King Reginald are
    // the guide's other two "-" rows. All seven store the same 15.
    let rounding = [1usize, 20, 25, 26, 27, 28, 30];
    let names = [
        "Prince Tristran",
        "King Reginald",
        "Prince Felix",
        "Horny",
        "Stone Knight",
        "Lord Of The Land",
        "Prince Balder",
    ];
    for (&index, name) in rounding.iter().zip(names) {
        assert_eq!(table.name(index).unwrap().trim(), name, "record {index}");
        assert_eq!(rate[index], 15, "{name}");
    }

    let mut values: Vec<i32> = rate.clone();
    values.sort_unstable();
    values.dedup();
    assert_eq!(
        values,
        vec![15, 16, 20, 24, 30, 32, 40],
        "the stored training rates the 44 rows use"
    );
}

#[test]
fn the_core_pays_each_keeper_creature_its_own_training_rate() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();
    let kinds = [
        (CreatureKind::Imp, "Imp"),
        (CreatureKind::Goblin, "Goblin"),
        (CreatureKind::Skeleton, "Skeleton"),
        (CreatureKind::Warlock, "Warlock"),
        (CreatureKind::DarkElf, "Dark Elf"),
        (CreatureKind::Mistress, "Mistress"),
        (CreatureKind::Troll, "Troll"),
        (CreatureKind::Salamander, "Salamander"),
        (CreatureKind::Vampire, "Vampire"),
        (CreatureKind::BileDemon, "Bile Demon"),
        (CreatureKind::BlackKnight, "Black Knight"),
        (CreatureKind::DarkAngel, "Dark Angel"),
        (CreatureKind::Horny, "Horny"),
    ];
    for (kind, name) in kinds {
        let index = (0..table.count() as usize)
            .find(|&index| table.name(index).unwrap().trim() == name)
            .unwrap_or_else(|| panic!("{name} is a shipped row"));
        let stored = word(table.record(index).unwrap(), 0x0F06);
        assert!(stored > 0, "{name} has a training rate");
        assert_eq!(
            kind.training_rate(),
            (stored / 4).max(1) as u32,
            "{name}: +0xF06 {stored} over the level cadence"
        );
    }
}

#[test]
fn the_core_heals_the_shipped_health_per_chicken() {
    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();
    let kinds = [
        (CreatureKind::Imp, "Imp"),
        (CreatureKind::Goblin, "Goblin"),
        (CreatureKind::Skeleton, "Skeleton"),
        (CreatureKind::Warlock, "Warlock"),
        (CreatureKind::DarkElf, "Dark Elf"),
        (CreatureKind::Mistress, "Mistress"),
        (CreatureKind::Troll, "Troll"),
        (CreatureKind::Salamander, "Salamander"),
        (CreatureKind::Vampire, "Vampire"),
        (CreatureKind::BileDemon, "Bile Demon"),
        (CreatureKind::BlackKnight, "Black Knight"),
        (CreatureKind::DarkAngel, "Dark Angel"),
        (CreatureKind::Horny, "Horny"),
    ];
    for (kind, name) in kinds {
        let index = (0..table.count() as usize)
            .find(|&index| table.name(index).unwrap().trim() == name)
            .unwrap_or_else(|| panic!("{name} is a shipped row"));
        let tenths = word(table.record(index).unwrap(), 0x0F0E);
        let expected = (tenths + 5) / 10;
        assert_eq!(
            kind.health_per_chicken(),
            expected,
            "{name}: +0xF0E stores {tenths} tenths"
        );
    }
}

#[test]
fn keeper_creature_spell_slots_match_the_shipped_tables() {
    use freedkii_core::{CreatureSpell, SpellSlot};

    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();

    // A creature's three cast slots are 24-byte entries at `record+0xDC4`:
    // the cooldown word at entry `+0x10`, the 1-based `CreatureSpells.kwd`
    // record at `+0x16` and the minimum level at `+0x17`.
    let modelled: [(u8, CreatureSpell); 18] = [
        (1, CreatureSpell::Fireball),
        (2, CreatureSpell::Firebomb),
        (3, CreatureSpell::Freeze),
        (4, CreatureSpell::Lightning),
        (5, CreatureSpell::GasCloud),
        (6, CreatureSpell::GasMissile),
        (7, CreatureSpell::GuidedBolt),
        (8, CreatureSpell::Slow),
        (10, CreatureSpell::Drain),
        (11, CreatureSpell::HailStorm),
        (31, CreatureSpell::DarkAngelHailStorm),
        (12, CreatureSpell::Arrow),
        (14, CreatureSpell::HealCreature),
        (19, CreatureSpell::Disruption),
        (26, CreatureSpell::SalamanderFireball),
        (35, CreatureSpell::DarkAngelFirebomb),
        (38, CreatureSpell::ReaperFireball),
        (39, CreatureSpell::SalamanderSpit),
    ];

    let kinds = [
        (CreatureKind::Imp, "Imp"),
        (CreatureKind::BileDemon, "Bile Demon"),
        (CreatureKind::Mistress, "Mistress"),
        (CreatureKind::Warlock, "Warlock"),
        (CreatureKind::DarkElf, "Dark Elf"),
        (CreatureKind::Vampire, "Vampire"),
        (CreatureKind::Salamander, "Salamander"),
        (CreatureKind::DarkAngel, "Dark Angel"),
        (CreatureKind::Horny, "Horny"),
    ];
    for (kind, name) in kinds {
        let index = (0..table.count() as usize)
            .find(|&index| table.name(index).unwrap().trim() == name)
            .unwrap_or_else(|| panic!("{name} is a shipped row"));
        let record = table.record(index).unwrap();
        let slots: &[SpellSlot] = kind.spell_slots();
        let mut listed = 0;
        for entry in 0..3 {
            let base = 0xDC4 + 24 * entry;
            let spell_id = record[base + 0x16];
            let level = record[base + 0x17];
            let cooldown = u16::from_le_bytes([record[base + 0x10], record[base + 0x11]]);
            let Some((_, spell)) = modelled.iter().find(|(id, _)| *id == spell_id).copied() else {
                assert!(
                    slots.iter().all(|slot| slot.spell.record() != spell_id),
                    "{name}: unmodelled row {spell_id} is not in the core's slots"
                );
                continue;
            };
            listed += 1;
            let slot = slots
                .iter()
                .find(|slot| slot.spell == spell)
                .unwrap_or_else(|| {
                    panic!("{name}: shipped spell {spell_id} is missing from the core's slots")
                });
            assert_eq!(slot.level, level, "{name}: {spell_id} minimum level");
            if cooldown == 0 {
                // The Dark Angel's later rows ship 0. The port paces them at
                // the species' own nonzero value (its first row) instead of
                // firing every tick, and says so in the slot table.
                let pace = slots
                    .iter()
                    .map(|slot| slot.cooldown)
                    .find(|&value| value != 0)
                    .unwrap_or(0);
                assert_eq!(slot.cooldown, pace, "{name}: {spell_id} shares the species pace");
            } else {
                assert_eq!(slot.cooldown, cooldown, "{name}: {spell_id} cooldown");
            }
        }
        assert_eq!(
            slots.len(),
            listed,
            "{name}: the core lists exactly the modelled shipped rows"
        );
    }
}

#[test]
fn creature_flags_and_immunity_bits_match_the_kwd_table() {
    use freedkii_core::{
        creature_record_flags, Creature, CHICKEN_IMMUNE_FLAG,
        TURNCOAT_IMMUNE_FLAG,
    };

    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();
    let flags_at = |index: usize| -> u32 {
        let record = table.record(index).unwrap();
        u32::from_le_bytes([
            record[0x0EFC],
            record[0x0EFD],
            record[0x0EFE],
            record[0x0EFF],
        ])
    };

    assert_eq!(table.count(), 44, "the table ships 44 creature records");
    for index in 0..table.count() as usize {
        let id = index as u8 + 1;
        assert_eq!(
            creature_record_flags(id),
            Some(flags_at(index)),
            "record {id} +0xEFC"
        );
    }

    let names = |mask: u32| -> Vec<(u8, String)> {
        (0..table.count() as usize)
            .filter_map(|index| {
                (flags_at(index) & mask != 0).then(|| {
                    (
                        index as u8 + 1,
                        table.name(index).unwrap().trim().to_string(),
                    )
                })
            })
            .collect()
    };
    let both = [
        (2, "Prince Tristran"),
        (21, "King Reginald"),
        (26, "Prince Felix"),
        (27, "Horny"),
        (28, "Stone Knight"),
        (29, "Lord Of The Land"),
        (31, "Prince Balder"),
    ];
    let turncoat: Vec<(u8, String)> = both
        .into_iter()
        .map(|(id, name)| (id, name.to_string()))
        .collect();
    let chicken: Vec<(u8, String)> = both
        .into_iter()
        .chain([(32, "Unique Firefly"), (40, "Unique Rogue")])
        .map(|(id, name)| (id, name.to_string()))
        .collect();
    assert_eq!(names(TURNCOAT_IMMUNE_FLAG), turncoat);
    assert_eq!(names(CHICKEN_IMMUNE_FLAG), chicken);

    for kind in CreatureKind::ALL {
        let index = kind.kwd_index() as usize - 1;
        let flags = flags_at(index);
        assert_eq!(kind.scoring_flags(), flags, "{} flags", kind.name());
        let creature = Creature::new(1, kind, (0, 0));
        assert_eq!(
            creature.is_turncoat_immune(),
            flags & TURNCOAT_IMMUNE_FLAG != 0,
            "{} turncoat immunity",
            kind.name()
        );
        assert_eq!(
            creature.is_chicken_immune(),
            flags & CHICKEN_IMMUNE_FLAG != 0,
            "{} chicken immunity",
            kind.name()
        );
    }
    for kind in HeroKind::ALL {
        let index = kind.kwd_index() as usize - 1;
        assert_eq!(
            kind.scoring_flags(),
            flags_at(index),
            "{} flags",
            kind.name()
        );
    }
}

#[test]
fn creature_job_entries_match_the_kwd_table() {
    use freedkii_core::{creature_record_has_job, creature_record_job_entries};

    let Some(bytes) = creature_bytes() else {
        eprintln!("skipped: set DK2_DATA to the game's Data directory");
        return;
    };
    let table = Table::parse(&bytes).unwrap();
    assert_eq!(table.count(), 44, "the table ships 44 creature records");
    for index in 0..table.count() as usize {
        let record = table.record(index).unwrap();
        let id = index as u8 + 1;
        let entries = creature_record_job_entries(id).unwrap();
        for (slot, entry) in entries.iter().enumerate() {
            let at = 0x0E14 + slot * 0xC;
            let job = u32::from_le_bytes([
                record[at],
                record[at + 1],
                record[at + 2],
                record[at + 3],
            ]);
            let first = u16::from_le_bytes([record[at + 4], record[at + 5]]);
            let second = u16::from_le_bytes([record[at + 6], record[at + 7]]);
            let weight = record[at + 8];
            assert_eq!(
                (u32::from(entry.job), entry.first, entry.second, entry.weight),
                (job, first, second, weight),
                "record {id} slot {slot} +0xE14"
            );
        }
        let mut expected = [false; 32];
        for entry in entries {
            if entry.job != 0 && (entry.job as usize) < expected.len() {
                expected[entry.job as usize] = true;
            }
        }
        for job in 0u8..32 {
            assert_eq!(
                creature_record_has_job(id, job),
                expected[job as usize],
                "record {id} job {job}"
            );
        }
    }
    assert!(creature_record_has_job(29, 9));
    let job9_rows: Vec<u8> = (1..=table.count() as u8)
        .filter(|id| creature_record_has_job(*id, 9))
        .collect();
    assert_eq!(job9_rows, vec![29], "only Lord Of The Land lists job 9");
}
