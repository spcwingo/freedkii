//! Reader for the `Variables.kld` / `GlobalVariables.kwd` simulation tables.
//!
//! The original does not hard-code its economy: paydays, tile work, portal
//! capacity, mana ceiling and the rest come from these records. The editor
//! ships a global table and each level may override any entry.
//!
//! ```text
//! 0x00  u32  record id            230
//! 0x04  u32  version              4
//! 0x08  u32  file size
//! 0x0C  u32  record id + 1        231
//! 0x10  u32  extra header size    28
//! 0x14  u32  record count
//! 0x18  u32  version
//! 0x1C  u32  unknown
//! 0x20  u32  unknown
//! 0x30  u32  record id + 2        232
//! 0x34  u32  content size         count * 16
//! 0x38       records
//! ```
//!
//! Every record is exactly 16 bytes: a `u32` variable id followed by twelve
//! payload bytes. Most are three `i32`s, but the id selects a different
//! interpretation for creature pools, availability, research, sacrifices and
//! creature statistics. `GlobalVariables.kwd` carries a trailing table after
//! the 608 records; only the declared `count` is read.

use std::collections::BTreeMap;
use std::fmt;

use freedkii_core::RoomKind;

/// Signature of a variables file.
pub const VARIABLES: u32 = 230;
/// Bytes of every record.
pub const RECORD_SIZE: usize = 16;
/// Bytes of the fixed container header.
pub const FIXED_HEADER: usize = 0x14;
/// Bytes of the trailer that precedes the content.
pub const CONTENT_TRAILER: usize = 8;

/// The variable ids the game reads by name.
///
/// Recovered from `GlobalVariables.kwd` and the level tables; the comments
/// give the shipped global value where it has one.
pub mod id {
    /// How much work one claim of a tile takes. Global 825. File record 4
    /// feeds setting slot 4 (`0x6dd5dc`) through the low stub chain, which
    /// the tile-work cluster reads at `0x48f21b`.
    pub const CLAIM_TILE_HEALTH: u16 = 4;
    /// Damage needed to take a floor from another owner. Global -140. File
    /// record 5 feeds setting slot 5 (`0x6dd5e0`) through the low stub
    /// chain.
    pub const ATTACK_TILE_HEALTH: u16 = 5;
    /// Repair work for a tile. Global 125. File record 6 feeds setting
    /// slot 6 (`0x6dd5e4`) through the low stub chain.
    pub const REPAIR_TILE_HEALTH: u16 = 6;
    /// Work to mine a gold seam. Global -300. File record 7 feeds setting
    /// slot 7 (`0x6dd5e8`) through the low stub chain, which the
    /// tile-work cluster reads at `0x48ef80`.
    pub const MINE_GOLD_HEALTH: u16 = 7;
    /// Work to dig rock. Global -5000. File record 8 feeds setting slot 8
    /// (`0x6dd5ec`) through the low stub chain; the dig step `0x48eb10`
    /// reads that slot for tiles outside the side word's ownership.
    pub const DIG_ROCK_HEALTH: u16 = 8;
    /// Dig power for a tile whose owner matches the side word. Global -130.
    /// File record 9 feeds setting slot 16 (`0x6dd60c`) through the low
    /// stub chain; the dig step `0x48eb10` reads it on its first ownership
    /// branch. What the side word (`0x6dd5d0`) names is not established.
    pub const DIG_OWN_TILE_HEALTH: u16 = 9;
    /// Dig power for a tile owned by another side. Global -8. File record
    /// 10 feeds setting slot 17 (`0x6dd610`); the dig step reads it on its
    /// third branch, and the no-XP wall step `0x490890` charges the slot
    /// directly with no fixed-point scaling.
    pub const DIG_ENEMY_TILE_HEALTH: u16 = 10;
    /// Damage a room takes per second of enemy claim. Global -4000. File
    /// record 14 feeds setting slot 12 (`0x6dd5fc`) through the low stub
    /// chain (index 10).
    pub const CONVERT_ROOM_HEALTH: u16 = 14;
    /// The walk scheduler's flat base, added to the squared creature count.
    /// Global 25. Entry 0 of the setter table (variable id 3, no shift)
    /// stores it into setting slot 3 (`0x6dd5d8`). Five shipped levels
    /// retune it (level 1 uses 18, `Secret1` 10000); the rest ride the
    /// global 25.
    pub const PORTAL_WALK_BASE: u16 = 3;
    /// Setting slot 19 (`0x6dd618`), the interval `FUN_004d10a0`
    /// multiplies a player's squared `+0x4d` count by at `0x4d10e3`.
    ///
    /// Variable 19 ships in no file, so the stub that would write the slot
    /// (`0x510b2a`, table entry 16) never fires. The slot's live writer is
    /// the level loader `0x5123d8`, which stores the `u16` at
    /// `level+0x12b6` — the level record's `+0x1182` cadence word, 4 in
    /// every shipped level — into it. Slot 19 is the level cadence, which
    /// is why 212 sites divide or multiply by it.
    pub const PORTAL_ATTRACTION_INTERVAL: u16 = 19;
    /// Variable 21, shipped as 4.
    ///
    /// It feeds its own setting slot 21 (`0x6dd620`), which `0x45415f` adds
    /// to a per-creature counter before comparing the sum with
    /// `creature+0x4c`; which action it paces is not identified. It does
    /// not set the portal walk's interval — that is slot 19, the level
    /// cadence.
    pub const UNIDENTIFIED_COOLDOWN: u16 = 21;
    /// Setting slot 20 (`0x6dd61c`), shipped 25.
    ///
    /// Setter `0x510b37` (table entry 17, variable 20) writes it, and record
    /// ids reach the dispatcher unchanged, so the file's variable 20 is its
    /// source. Its only reader, `0x48ef55`, loads it when the dug target's
    /// definition has bit 1 of `+0x17b` set (impassable or liquid ground)
    /// and jumps to `0x48f0ac`, which adds it to `[[creature+0x2a]+0x15a]`
    /// — a counter on the object at `creature+0x2a`, not a replacement tile.
    /// The flag-clear path instead works through `0x436980` and setting
    /// slot 7 (`0x6dd5e8`, mine-gold power, -300).
    pub const IMPASSABLE_TILE_DIG_VALUE: u16 = 20;
    /// Budget of the `Increase Gold` special. Global 10000; `Level17`
    /// overrides it to 50000.
    ///
    /// Setter `0x510b92` (table entry 24, variable id 27) stores the dword at
    /// `0x6dd63c`; the special's body `0x49b5a0` loads it, spends it topping
    /// up Treasury rooms and an intact Dungeon Heart, and drops any remainder
    /// as a loose gold pile at the special's tile via `0x449c50`.
    pub const SPECIAL_OBJECT_GOLD: u16 = 27;
    /// Capacity units of a Dungeon Heart for the `Increase Gold` special.
    /// Global 1000, overridden by no shipped level.
    ///
    /// Setter `0x51113a` (variable 178) stores it at global `0x6dd630`, the
    /// Heart's Increase Gold slot 25. The special `0x49b5a0` reads it and
    /// shifts left four, giving the Heart 16000 gold of capacity.
    pub const HEART_INCREASE_GOLD_SLOTS: u16 = 178;
    /// Mana the `Mana Boost` special adds. Global 50000, overridden nowhere.
    ///
    /// Setter `0x510b9f` (table entry 25, variable id 28) stores the dword at
    /// `0x6dd640`; the special's body `0x49affd` adds it to the player's
    /// mana (`+0xff2`).
    pub const SPECIAL_OBJECT_MANA: u16 = 28;
    /// The hatchery's laying base, in engine turns. Shipped 16.
    ///
    /// File record 18 feeds setting slot 18 (`0x6dd614`) through the stub at
    /// `0x510b1d` (table entry 15, variable 18): record ids reach the
    /// dispatcher unchanged, so variable N writes slot N across this range.
    /// Slot 18 is what the hatchery init (`0x4d2fd1`) and resize
    /// (`0x4d33d3`) multiply by the cadence. The initialiser zeroes every
    /// single-word slot and the image holds no immediate store to any of
    /// them, so a nonzero slot arrives only through its setter; the routing
    /// runs, as the experience word shows — zero at init, 8 paid by the
    /// game, and its only writer is variable 179's stub. No shipped level
    /// overrides variable 18.
    pub const HATCHERY_GENERATION_BASE: u16 = 18;
    /// Cap on the per-player counter that gates chicken laying. Global 12.
    ///
    /// Setter `0x510dbb` stores the byte at `0x6dd953`; the hatchery tick
    /// `0x4d3726` calls `FUN_004da430` (which maps the room's `+0x1d` owner
    /// word through the table at `0x6d95c8`) and lays only while
    /// `[player + 0x1c1] < 0x6dd953`. The setter at `0x4d3470` writes that
    /// `+0x1c1` byte, raised on type-9 creation (`0x4b6527`) and lowered on
    /// removal (`0x4b656b`, `0x4ab9bd`), so it counts live type-9 things.
    /// Whether those are chickens is not established in this build (chicken
    /// creation uses type `0x2f`, pattern search type `0x23`), so the port
    /// applies the shipped 12 as a per-side live-chicken ceiling. No shipped
    /// level overrides it.
    pub const CHICKEN_LAYING_CAP: u16 = 86;
    /// Torture kill percentage at `0x6dda75`. Global 0.
    ///
    /// The setter table reads the byte into `0x6dda75`; state-15 think
    /// (`0x476230`) rolls the map RNG `% 100` and calls vtable `+0x20`
    /// when the remainder is below this byte.
    pub const TORTURE_DEATH_PERCENT: u16 = 234;
    /// Hit points a dead body keeps before it rots. Global 60 s.
    pub const DEAD_BODY_DIES_AFTER_SECONDS: u16 = 23;
    /// Gold a treasury tile can hold. Global 3000.
    pub const MAX_GOLD_PER_TREASURY_TILE: u16 = 24;
    /// Seconds between paydays. Global 600; level 1 uses 1200.
    pub const PAY_DAY_FREQUENCY_SECONDS: u16 = 33;
    /// Seconds before the very first payday. Global 600.
    pub const TIME_BEFORE_FIRST_PAY_DAY_SECONDS: u16 = 51;
    /// Creatures the first portal supports. Global 15.
    pub const CREATURES_SUPPORTED_BY_FIRST_PORTAL: u16 = 73;
    /// Extra creatures each additional portal supports. Global 5.
    pub const CREATURES_SUPPORTED_PER_ADDITIONAL_PORTAL: u16 = 177;
    /// Imps a Keeper needs before the free imp timer starts. Global 4.
    pub const MINIMUM_IMP_THRESHOLD: u16 = 94;
    /// Seconds between free imps while below the threshold. Global 5.
    pub const TIME_BEFORE_FREE_IMP_GENERATED_SECONDS: u16 = 95;
    /// Highest training-room level. Global 4.
    pub const TRAINING_ROOM_MAX_EXPERIENCE_LEVEL: u16 = 126;
    /// Experience the training path grants per tick. Global 8. The variable's
    /// setter (`0x511147`) stores into `0x6dd9e6`, the word `0x48eb10` hands to
    /// the experience function.
    pub const EXPERIENCE_INCREASE_TRAINING: u16 = 179;
    /// Experience a removal costs. Global 0, so the shipped penalty path never
    /// subtracts. Setter `0x510f43` stores into `0x6dd98c`.
    pub const EXPERIENCE_PENALTY: u16 = 132;
    /// Mana a heart holds. Global 32000.
    pub const DUNGEON_HEART_MAX_MANA_INCREASE: u16 = 166;
    /// Mana a heart generates per second. Global 30.
    pub const DUNGEON_HEART_MANA_GENERATION_INCREASE_PER_SECOND: u16 = 167;
    /// Hit points of the dungeon heart object. Global 100000.
    pub const DUNGEON_HEART_OBJECT_HEALTH: u16 = 174;
    /// Sell value of a room, percent of cost. Global 50.
    pub const ROOM_SELL_VALUE_PERCENTAGE_OF_COST: u16 = 104;
    /// Sell value of a door, percent of cost. Global 50.
    pub const DOOR_SELL_VALUE_PERCENTAGE_OF_COST: u16 = 105;
    /// Sell value of a trap, percent of cost. Global 50.
    pub const TRAP_SELL_VALUE_PERCENTAGE_OF_COST: u16 = 106;
    /// Percentage a converted creature adds on top of its own mana
    /// contribution. Global 0, so the shipped `(0 + 100) %` changes nothing.
    /// Setter `0x510e9f` stores the word `0x6dd978`; the creature tick reads it
    /// at `0x4767de` only when the creature's `+0x3e9` bit 4
    /// (`HasBeenConverted`) is set.
    pub const CONVERTED_CREATURE_MANA_GAIN_PERCENTAGE: u16 = 112;
    /// Health a creature regains per repair tick. Global 33, overridden
    /// nowhere.
    ///
    /// Setter `0x510ec9` (table entry 112, variable id 115) stores the word at
    /// `0x6dd97e`; the per-creature repair step `0x476600` reads it at
    /// `0x4766ef` and hands `min(missing health, word)` to `0x4a98b0`. The
    /// gate byte `+0xaf` makes that every fifth tick. The step never looks at
    /// a room, so this is not lair healing.
    pub const CREATURE_REPAIR_HEALTH: u16 = 115;
    /// Parameter of the six effect elements the same repair step emits. Global
    /// -275, overridden nowhere. Setter `0x510e4f` (table entry 99, variable id
    /// 102) stores the word at `0x6dd970`.
    pub const CREATURE_REPAIR_EFFECT: u16 = 102;
    /// The original's full mana bar. Global 200000.
    pub const MAXIMUM_MANA_THRESHOLD: u16 = 222;
    /// Cap on a player's gross mana income for one iteration of the mana
    /// clock. Global 500. Setter `0x51138a` stores the word `0x6dda76`, which
    /// both the tick at `0x4b73f4` and the HUD forecast at `0x4b7a37` clamp
    /// the sum of `ManaGainPerSecond`, `BasicManaPerSecond` and
    /// `OneShotManaGain` to.
    pub const MAXIMUM_MANA_GAIN_PER_SECOND: u16 = 235;
    /// Creatures in a full possession group. Global 8.
    pub const MAXIMUM_GROUP_NUMBER_OF_FOLLOWERS: u16 = 223;
    /// The spell target picker's cone in degrees, the word `0x6dd9f6`.
    /// `0x509080` seeds its best score with `cone * 0x800 / 0x168`; the
    /// shipped global is 45, and a level's own `Variables.kld` overrides it
    /// like any other rule. `Sec` and `Secret2` ship 0, which refuses every
    /// target.
    pub const SPELL_TARGET_CONE: u16 = 187;
}

/// One scalar variable: `i32` value plus two words the original keeps beside
/// it (both zero for every shipped entry).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MiscVariable {
    /// The value.
    pub value: i32,
    /// First spare word.
    pub unknown1: i32,
    /// Second spare word.
    pub unknown2: i32,
}

/// A portal/creature pool entry (`CREATURE_POOL`, id 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreaturePool {
    /// `Creatures.kwd` id.
    pub creature: i32,
    /// How many the player may still attract.
    pub value: i32,
    /// Owning player id.
    pub player: i32,
}

/// `AVAILABILITY` kind that names a room record.
pub const KIND_ROOM: i16 = 1;
/// `AVAILABILITY` kind that names a `Creatures.kwd` record.
pub const KIND_CREATURE: i16 = 2;
/// `AVAILABILITY` kind that names a `Traps.kwd` record.
pub const KIND_TRAP: i16 = 3;
/// `AVAILABILITY` kind that names a `Doors.kwd` record.
pub const KIND_DOOR: i16 = 4;
/// `AVAILABILITY` kind that names a `KeeperSpells.kwd` record.
pub const KIND_SPELL: i16 = 5;

/// The `AVAILABILITY` states the original stores.
pub mod state {
    /// In the room. Not built from the menu? The original hides it.
    pub const HIDDEN: i32 = 1;
    /// Shown as something the library can research.
    pub const RESEARCHABLE: i32 = 2;
    /// Offered in the build menu.
    pub const AVAILABLE: i32 = 3;
    /// Named but not buildable.
    pub const LOCKED: i32 = 4;
}

/// A room/door/trap/spell/creature availability entry (`AVAILABILITY`, id 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Availability {
    /// 1 room, 2 creature, 3 trap, 4 door, 5 spell.
    pub kind: i16,
    /// Owning player id.
    pub player: u16,
    /// Id inside that kind's table.
    pub type_id: i32,
    /// 1 hidden, 2 researchable, 3 available, 4 locked room.
    pub value: i32,
}

/// One step of the library research order (`RESEARCH_ORDER`, id 17).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResearchStep {
    /// 1 room, 2 door, 3 trap, 4 spell.
    pub kind: i32,
    /// Id inside that kind's table.
    pub type_id: i32,
    /// Research points this step costs.
    pub points: i32,
}

/// A sacrifice recipe (`SACRIFICES_ID`, id 43).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sacrifice {
    /// Kind of the first ingredient: 0 none, 1 creature, 2 object, 3 spell.
    pub type1: u8,
    /// Id of the first ingredient.
    pub id1: u8,
    /// Kind of the second ingredient.
    pub type2: u8,
    /// Id of the second ingredient.
    pub id2: u8,
    /// Kind of the third ingredient.
    pub type3: u8,
    /// Id of the third ingredient.
    pub id3: u8,
    /// 0 none, 1 creature, 2 object, 3 gold, 4 mana, 5 spell, 6 happy,
    /// 7 unhappy, 8 angry, 9 easter egg.
    pub reward: u8,
    /// Speech played on success.
    pub speech: u8,
    /// Reward magnitude.
    pub reward_value: i32,
}

/// One creature-stat increase (`CREATURE_STATS_ID`, id 65), including the
/// separate first-person table (id 224).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreatureStat {
    /// Stat index; see the stat table in `PORTING.md`.
    pub stat: i32,
    /// Increase or value.
    pub value: i32,
    /// Creature level the row applies to.
    pub level: i32,
}

/// A player alliance (`PLAYER_ALLIANCE`, id 66).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alliance {
    /// First player.
    pub player_one: i32,
    /// Second player.
    pub player_two: i32,
    /// Reason/flag.
    pub unknown: i32,
}

/// A record whose id the game does not interpret (0 and 77 in the shipped
/// tables), kept so nothing is silently dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownVariable {
    /// Variable id.
    pub id: i32,
    /// Value.
    pub value: i32,
    /// First spare word.
    pub unknown1: i32,
    /// Second spare word.
    pub unknown2: i32,
}

/// A parsed variables table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VariablesFile {
    /// Scalar variables by id, in ascending order.
    pub misc: BTreeMap<u16, MiscVariable>,
    /// Creature pools.
    pub creature_pools: Vec<CreaturePool>,
    /// Availability rows.
    pub availability: Vec<Availability>,
    /// Research order, in file order.
    pub research_order: Vec<ResearchStep>,
    /// Sacrifice recipes.
    pub sacrifices: Vec<Sacrifice>,
    /// Creature statistics.
    pub creature_stats: Vec<CreatureStat>,
    /// First-person creature statistics.
    pub first_person_stats: Vec<CreatureStat>,
    /// Alliances.
    pub alliances: Vec<Alliance>,
    /// Uninterpreted records.
    pub unknown: Vec<UnknownVariable>,
}

impl VariablesFile {
    /// Parse a `*Variables.kld` or `GlobalVariables.kwd`.
    pub fn parse(bytes: &[u8]) -> Result<VariablesFile, VariablesError> {
        if bytes.len() < FIXED_HEADER + CONTENT_TRAILER {
            return Err(VariablesError::TooShort);
        }
        let signature = u32_at(bytes, 0);
        if signature != VARIABLES {
            return Err(VariablesError::WrongSignature {
                expected: VARIABLES,
                found: signature,
            });
        }
        let declared = u32_at(bytes, 0x08) as usize;
        if declared != bytes.len() {
            // The global file's size word covers the whole `.kwd`; a level
            // file covers itself. Both must at least fit their records.
            if declared > bytes.len() {
                return Err(VariablesError::LengthMismatch {
                    declared,
                    actual: bytes.len(),
                });
            }
        }
        let extra = u32_at(bytes, 0x10) as usize;
        let start = FIXED_HEADER + extra + CONTENT_TRAILER;
        if start > bytes.len() {
            return Err(VariablesError::BadContent {
                start,
                count: 0,
                length: bytes.len(),
            });
        }
        let count = u32_at(bytes, 0x14) as usize;
        let end = start
            .checked_add(count * RECORD_SIZE)
            .ok_or(VariablesError::BadContent {
                start,
                count,
                length: bytes.len(),
            })?;
        if end > bytes.len() {
            return Err(VariablesError::BadContent {
                start,
                count,
                length: bytes.len(),
            });
        }

        let mut file = VariablesFile::default();
        for record in bytes[start..end].chunks_exact(RECORD_SIZE) {
            let variable_id = i32_at(record, 0);
            let payload = &record[4..16];
            match variable_id {
                1 => file.creature_pools.push(CreaturePool {
                    creature: i32_at(payload, 0),
                    value: i32_at(payload, 4),
                    player: i32_at(payload, 8),
                }),
                2 => file.availability.push(Availability {
                    kind: i16_at(payload, 0),
                    player: u16_at(payload, 2),
                    type_id: i32_at(payload, 4),
                    value: i32_at(payload, 8),
                }),
                17 => file.research_order.push(ResearchStep {
                    kind: i32_at(payload, 0),
                    type_id: i32_at(payload, 4),
                    points: i32_at(payload, 8),
                }),
                43 => file.sacrifices.push(Sacrifice {
                    type1: payload[0],
                    id1: payload[1],
                    type2: payload[2],
                    id2: payload[3],
                    type3: payload[4],
                    id3: payload[5],
                    reward: payload[6],
                    speech: payload[7],
                    reward_value: i32_at(payload, 8),
                }),
                65 => file.creature_stats.push(CreatureStat {
                    stat: i32_at(payload, 0),
                    value: i32_at(payload, 4),
                    level: i32_at(payload, 8),
                }),
                224 => file.first_person_stats.push(CreatureStat {
                    stat: i32_at(payload, 0),
                    value: i32_at(payload, 4),
                    level: i32_at(payload, 8),
                }),
                66 => file.alliances.push(Alliance {
                    player_one: i32_at(payload, 0),
                    player_two: i32_at(payload, 4),
                    unknown: i32_at(payload, 8),
                }),
                0 | 77 => file.unknown.push(UnknownVariable {
                    id: variable_id,
                    value: i32_at(payload, 0),
                    unknown1: i32_at(payload, 4),
                    unknown2: i32_at(payload, 8),
                }),
                other => {
                    let id = u16::try_from(other).map_err(|_| VariablesError::BadId(other))?;
                    file.misc.insert(
                        id,
                        MiscVariable {
                            value: i32_at(payload, 0),
                            unknown1: i32_at(payload, 4),
                            unknown2: i32_at(payload, 8),
                        },
                    );
                }
            }
        }
        Ok(file)
    }

    /// Merge a level's table over a global one. Scalars override by id; lists
    /// are concatenated in the original's load order (global, then level).
    pub fn over(mut global: VariablesFile, level: &VariablesFile) -> VariablesFile {
        global
            .misc
            .extend(level.misc.iter().map(|(id, v)| (*id, *v)));
        global
            .creature_pools
            .extend(level.creature_pools.iter().copied());
        global
            .availability
            .extend(level.availability.iter().copied());
        global
            .research_order
            .extend(level.research_order.iter().copied());
        global.sacrifices.extend(level.sacrifices.iter().copied());
        global
            .creature_stats
            .extend(level.creature_stats.iter().copied());
        global
            .first_person_stats
            .extend(level.first_person_stats.iter().copied());
        global.alliances.extend(level.alliances.iter().copied());
        global.unknown.extend(level.unknown.iter().copied());
        global
    }

    /// The scalar variable with `id`, if this table defines it.
    pub fn get(&self, id: u16) -> Option<MiscVariable> {
        self.misc.get(&id).copied()
    }

    /// The value of a scalar variable.
    pub fn value(&self, id: u16) -> Option<i32> {
        self.get(id).map(|variable| variable.value)
    }

    /// The value of a scalar variable, or `default` when it is absent.
    pub fn value_or(&self, id: u16, default: i32) -> i32 {
        self.value(id).unwrap_or(default)
    }

    /// The rooms this table opens to `player`.
    ///
    /// A room row names a 1-based `Rooms.kwd` record and a state: 1 hidden,
    /// 2 researchable, 3 available or 4 locked. Only 3 opens the room. Rows
    /// with player 0 are the level's base state and the player's own rows
    /// override them in file order; a room neither names is not offered.
    ///
    /// Level 1 pins both halves. Its base rows open exactly Treasury, Lair,
    /// Portal, Hatchery and Library, and its player-3 rows then hide the
    /// Treasury and the Library and lock the Portal; the level's own script
    /// only ever teaches the Lair and the Hatchery ("Your Goblins need a
    /// Lair", "It is time to build a Hatchery"), which is what the merged
    /// table leaves.
    pub fn available_rooms(&self, player: u16) -> Vec<RoomKind> {
        self.available_records(KIND_ROOM, player)
            .into_iter()
            .filter_map(|id| RoomKind::from_kwd_index(id as u32))
            .collect()
    }

    /// The records of one availability kind this player has been granted.
    ///
    /// The rows merge as [`VariablesFile::available_rooms`] describes: player
    /// 0 is the base, the player's own rows override it in file order, and a
    /// record neither names is not granted. The ids are 1-based records in
    /// the table the kind names, so the caller maps them to its own kinds.
    pub fn available_records(&self, kind: i16, player: u16) -> Vec<i32> {
        self.records_in_state(kind, player, state::AVAILABLE)
    }

    /// The records of one availability kind this player may research.
    ///
    /// State 2 means the original's library can study the object: it is not
    /// in the menu yet, but research can grant it. The shipped global table
    /// leaves the ten traps it names researchable, and most campaign levels
    /// leave one or more spells that way, so a level's own rows pick which
    /// of them its library may study.
    pub fn researchable_records(&self, kind: i16, player: u16) -> Vec<i32> {
        self.records_in_state(kind, player, state::RESEARCHABLE)
    }

    /// The records of one availability kind left in `wanted` for this player.
    ///
    /// The rows merge as [`VariablesFile::available_rooms`] describes: player
    /// 0 is the base, the player's own rows override it in file order, and a
    /// record neither names is not listed.
    fn records_in_state(&self, kind: i16, player: u16, wanted: i32) -> Vec<i32> {
        let mut states = std::collections::BTreeMap::new();
        for row in &self.availability {
            if row.kind != kind || (row.player != 0 && row.player != player) {
                continue;
            }
            states.insert(row.type_id, row.value);
        }
        states
            .into_iter()
            .filter(|(_, value)| *value == wanted)
            .map(|(id, _)| id)
            .collect()
    }

    /// The `Creatures.kwd` records this player may recruit from a portal.
    ///
    /// Creature rows work like the room ones: player 0 is the level's base
    /// and the player's own rows override it, and only state 3 is granted.
    /// Level 1 grants the Goblin, which is what its tutorial recruits; level 8
    /// grants the eight creatures that realm's portal offers.
    pub fn available_creatures(&self, player: u16) -> Vec<u8> {
        self.available_records(KIND_CREATURE, player)
            .into_iter()
            .map(|id| id as u8)
            .collect()
    }
}

/// Why a variables table could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariablesError {
    /// Too short for the container header.
    TooShort,
    /// Another signature than [`VARIABLES`].
    WrongSignature {
        /// Expected signature.
        expected: u32,
        /// Found signature.
        found: u32,
    },
    /// The length word disagrees with the file.
    LengthMismatch {
        /// Declared length.
        declared: usize,
        /// Actual length.
        actual: usize,
    },
    /// The declared record count does not fit the file.
    BadContent {
        /// Content start.
        start: usize,
        /// Declared records.
        count: usize,
        /// File length.
        length: usize,
    },
    /// A variable id that cannot be a `u16`.
    BadId(i32),
}

impl fmt::Display for VariablesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VariablesError::TooShort => write!(f, "too short for a variables header"),
            VariablesError::WrongSignature { expected, found } => {
                write!(f, "expected signature {expected}, found {found}")
            }
            VariablesError::LengthMismatch { declared, actual } => {
                write!(f, "file says {declared} bytes but has {actual}")
            }
            VariablesError::BadContent {
                start,
                count,
                length,
            } => write!(f, "{count} records from {start} do not fit {length} bytes"),
            VariablesError::BadId(id) => write!(f, "variable id {id} is out of range"),
        }
    }
}

impl std::error::Error for VariablesError {}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn i16_at(bytes: &[u8], offset: usize) -> i16 {
    u16_at(bytes, offset) as i16
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn i32_at(bytes: &[u8], offset: usize) -> i32 {
    u32_at(bytes, offset) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(records: &[(i32, [u8; 12])]) -> Vec<u8> {
        let content = records.len() * RECORD_SIZE;
        let mut bytes = vec![0u8; 0x38 + content];
        bytes[0..4].copy_from_slice(&VARIABLES.to_le_bytes());
        bytes[4..8].copy_from_slice(&4u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&((0x38 + content) as u32).to_le_bytes());
        bytes[12..16].copy_from_slice(&(VARIABLES + 1).to_le_bytes());
        bytes[16..20].copy_from_slice(&28u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&(records.len() as u32).to_le_bytes());
        bytes[0x34..0x38].copy_from_slice(&(content as u32).to_le_bytes());
        for (index, (id, payload)) in records.iter().enumerate() {
            let at = 0x38 + index * RECORD_SIZE;
            bytes[at..at + 4].copy_from_slice(&id.to_le_bytes());
            bytes[at + 4..at + 16].copy_from_slice(payload);
        }
        bytes
    }

    #[test]
    fn reads_scalars_and_special_records() {
        let mut scalar = [0u8; 12];
        scalar[0..4].copy_from_slice(&825i32.to_le_bytes());
        let mut pool = [0u8; 12];
        pool[0..4].copy_from_slice(&7i32.to_le_bytes());
        pool[4..8].copy_from_slice(&15i32.to_le_bytes());
        pool[8..12].copy_from_slice(&3i32.to_le_bytes());
        let bytes = build(&[(4, scalar), (1, pool)]);
        let file = VariablesFile::parse(&bytes).unwrap();
        assert_eq!(file.value(id::CLAIM_TILE_HEALTH), Some(825));
        assert_eq!(
            file.creature_pools,
            vec![CreaturePool {
                creature: 7,
                value: 15,
                player: 3
            }]
        );
    }

    #[test]
    fn level_values_override_global_ones() {
        let mut global_scalar = [0u8; 12];
        global_scalar[0..4].copy_from_slice(&600i32.to_le_bytes());
        let mut level_scalar = [0u8; 12];
        level_scalar[0..4].copy_from_slice(&1200i32.to_le_bytes());
        let global = VariablesFile::parse(&build(&[(33, global_scalar)])).unwrap();
        let level = VariablesFile::parse(&build(&[(33, level_scalar)])).unwrap();
        let merged = VariablesFile::over(global, &level);
        assert_eq!(merged.value(id::PAY_DAY_FREQUENCY_SECONDS), Some(1200));
    }

    #[test]
    fn availability_opens_only_the_rooms_the_level_offers() {
        let row = |kind: i16, player: u16, room: i32, value: i32| {
            let mut payload = [0u8; 12];
            payload[0..2].copy_from_slice(&kind.to_le_bytes());
            payload[2..4].copy_from_slice(&player.to_le_bytes());
            payload[4..8].copy_from_slice(&room.to_le_bytes());
            payload[8..12].copy_from_slice(&value.to_le_bytes());
            payload
        };
        // Level 1: the base rows open treasury, lair, portal, hatchery and
        // library, then the human's own rows hide the treasury and the
        // library and lock the portal. The script only teaches Lair and
        // Hatchery, so that is the whole menu.
        let file = VariablesFile::parse(&build(&[
            (2, row(KIND_ROOM, 0, 1, state::AVAILABLE)),
            (2, row(KIND_ROOM, 0, 2, state::AVAILABLE)),
            (2, row(KIND_ROOM, 0, 3, state::AVAILABLE)),
            (2, row(KIND_ROOM, 0, 4, state::AVAILABLE)),
            (2, row(KIND_ROOM, 0, 6, state::AVAILABLE)),
            (2, row(KIND_ROOM, 3, 1, state::HIDDEN)),
            (2, row(KIND_ROOM, 3, 3, state::LOCKED)),
            (2, row(KIND_ROOM, 3, 6, state::HIDDEN)),
        ]))
        .unwrap();
        assert_eq!(
            file.available_rooms(3),
            vec![RoomKind::Lair, RoomKind::Hatchery],
            "the base rows open five rooms and the human's rows close three"
        );
        // Level 2 grants the Training Room on top of the base set.
        let file = VariablesFile::parse(&build(&[
            (2, row(KIND_ROOM, 0, 2, state::AVAILABLE)),
            (2, row(KIND_ROOM, 3, 7, state::AVAILABLE)),
            (2, row(KIND_ROOM, 3, 1, state::HIDDEN)),
        ]))
        .unwrap();
        assert_eq!(
            file.available_rooms(3),
            vec![RoomKind::Lair, RoomKind::TrainingRoom],
            "an unmentioned room is not offered"
        );
        // The creature rows use the same merge: level 1 grants the Goblin.
        let file = VariablesFile::parse(&build(&[
            (2, row(KIND_CREATURE, 3, 7, state::AVAILABLE)),
            (2, row(KIND_CREATURE, 3, 5, state::HIDDEN)),
        ]))
        .unwrap();
        assert_eq!(file.available_creatures(3), vec![7]);

        // Traps, doors and spells use the same merge: level 1's base rows make
        // every trap researchable and its own rows hide trap 1, so none of
        // the ten is granted.
        let file = VariablesFile::parse(&build(&[
            (2, row(KIND_TRAP, 0, 1, state::RESEARCHABLE)),
            (2, row(KIND_TRAP, 0, 2, state::RESEARCHABLE)),
            (2, row(KIND_TRAP, 3, 1, state::HIDDEN)),
            (2, row(KIND_DOOR, 3, 1, state::AVAILABLE)),
            (2, row(KIND_SPELL, 3, 10, state::AVAILABLE)),
        ]))
        .unwrap();
        assert_eq!(file.available_records(KIND_TRAP, 3), Vec::<i32>::new());
        assert_eq!(file.available_records(KIND_DOOR, 3), vec![1]);
        assert_eq!(file.available_records(KIND_SPELL, 3), vec![10]);
    }

    #[test]
    fn researchable_rows_are_the_librarys_shortlist() {
        let row = |kind: i16, player: u16, id: i32, value: i32| {
            let mut payload = [0u8; 12];
            payload[0..2].copy_from_slice(&kind.to_le_bytes());
            payload[2..4].copy_from_slice(&player.to_le_bytes());
            payload[4..8].copy_from_slice(&id.to_le_bytes());
            payload[8..12].copy_from_slice(&value.to_le_bytes());
            payload
        };
        // The base rows leave spells 4 and 6 researchable; the human's own
        // row then grants 6, so only 4 is left to study.
        let file = VariablesFile::parse(&build(&[
            (2, row(KIND_SPELL, 0, 4, state::RESEARCHABLE)),
            (2, row(KIND_SPELL, 0, 6, state::RESEARCHABLE)),
            (2, row(KIND_SPELL, 3, 6, state::AVAILABLE)),
            (2, row(KIND_TRAP, 0, 1, state::RESEARCHABLE)),
        ]))
        .unwrap();
        assert_eq!(file.researchable_records(KIND_SPELL, 3), vec![4]);
        assert_eq!(file.available_records(KIND_SPELL, 3), vec![6]);
        assert_eq!(file.researchable_records(KIND_TRAP, 3), vec![1]);
    }

    #[test]
    fn rejects_a_truncated_table() {
        let mut bytes = build(&[]);
        bytes[0x14..0x18].copy_from_slice(&4u32.to_le_bytes());
        assert!(matches!(
            VariablesFile::parse(&bytes),
            Err(VariablesError::BadContent { .. })
        ));
    }
}
