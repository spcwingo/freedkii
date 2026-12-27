//! The sibling `.kld` layers of a level: placed things and player setup.
//!
//! A retail level is six files. `<Name>Map.kld` is the terrain; the others
//! share the same chunked container:
//!
//! ```text
//! 0x00  u32  signature            190 = things, 180 = players
//! 0x04  u32  byte size            4
//! 0x08  u32  file size            equals the byte length
//! 0x0C  u32  signature + 1
//! 0x10  u32  extra header size            28 for these layers
//! 0x14       extra header         count, version, two timestamps
//! 0x30  u32  signature + 2
//! 0x34  u32  content size
//! 0x38       content
//! ```
//!
//! The content begins at `0x1C + extra_header_size`, the two words before it
//! are `signature + 2` and the content length. Every shipped things file
//! satisfies `content_start + content_size == file_size`.
//!
//! Each thing is `type u32`, `data_size u32`, then `data_size` bytes. The
//! layout of every type below was recovered from the shipped files and the
//! editor's own structure tables: the keeper creature record is 28 bytes, the
//! good creature 32, the room thing 20, the object thing 24, the trap 16, the
//! door 20, the action point 56 and the hero party 555. A shipped file only
//! contains types whose size matches, which is how each layout is confirmed.
//!
//! Creature ids are the game's own: `Creatures.kwd` record `n` stores its id
//! at offset `0xF4B`, giving Imp 1, Bile Demon 3, Mistress 4, Warlock 5, Dark
//! Elf 6, Goblin 7, Vampire 8, Skeleton 9, Troll 10, Salamander 11, Knight 13,
//! Dwarf 14, Giant 15, Wizard 16, Elven Archer 17, Thief 18, Monk 19, Fairy
//! 20, Black Knight 22, Rogue 24, Guard 25 and Horny 27, with the princes and
//! kings 2, 21, 26, 29, 31 and unique variants 32..44.

use freedkii_core::{CreatureKind, HeroKind};
use std::fmt;

/// Signature of `Things.kld`.
pub const THINGS: u32 = 190;
/// Signature of `Players.kld`.
pub const PLAYERS: u32 = 180;
/// Signature of a level definition file, `<Name>.kwd`.
pub const LEVEL: u32 = 220;
/// Bytes of the fixed container header before the signature-specific block.
pub const FIXED_HEADER: usize = 0x14;
/// Bytes of the trailer that precedes the content (`signature + 2`, size).
pub const CONTENT_TRAILER: usize = 8;

/// The names of `Creatures.kwd` in id order, id 1 first.
pub const CREATURE_NAMES: [&str; 44] = [
    "Imp",
    "Prince Tristran",
    "Bile Demon",
    "Mistress",
    "Warlock",
    "Dark Elf",
    "Goblin",
    "Vampire",
    "Skeleton",
    "Troll",
    "Salamander",
    "Firefly",
    "Knight",
    "Dwarf",
    "Giant",
    "Wizard",
    "Elven Archer",
    "Thief",
    "Monk",
    "Fairy",
    "King Reginald",
    "Black Knight",
    "Dark Angel",
    "Rogue",
    "Guard",
    "Prince Felix",
    "Horny",
    "Stone Knight",
    "Lord Of The Land",
    "Royal Guard",
    "Prince Balder",
    "Unique Firefly",
    "Unique Goblin",
    "Unique Warlock",
    "Unique Troll",
    "Unique Dark Elf",
    "Unique Skeleton",
    "Unique Mistress",
    "Unique Salamander",
    "Unique Rogue",
    "Unique Bile Demon",
    "Unique Vampire",
    "Unique Black Knight",
    "Unique Dark Angel",
];

/// Why a `.kld` layer could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataError {
    /// Too short for the container header.
    TooShort,
    /// A different signature than the caller expected.
    WrongSignature {
        /// Expected signature.
        expected: u32,
        /// Signature found in the file.
        found: u32,
    },
    /// The size word at `0x08` does not match the file length.
    LengthMismatch {
        /// Declared length.
        declared: u32,
        /// Actual length.
        actual: usize,
    },
    /// The content range is inconsistent with the file length.
    BadContent {
        /// Offset where the content starts.
        start: usize,
        /// Declared content length.
        size: usize,
        /// Length of the file.
        length: usize,
    },
    /// A thing header or payload does not fit in the content.
    BadThing {
        /// Offset of the thing inside the file.
        offset: usize,
        /// Type word that was read.
        kind: u32,
        /// Declared payload size.
        size: u32,
    },
    /// A player record does not fit the declared count.
    BadPlayers {
        /// Declared player count.
        count: u32,
        /// Content length in bytes.
        size: usize,
    },
    /// A name is not valid UTF-8.
    BadName,
}

impl fmt::Display for DataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DataError::TooShort => write!(f, "too short for a .kld header"),
            DataError::WrongSignature { expected, found } => {
                write!(f, "layer has signature {found}, expected {expected}")
            }
            DataError::LengthMismatch { declared, actual } => {
                write!(
                    f,
                    "header declares {declared} bytes but the file is {actual}"
                )
            }
            DataError::BadContent {
                start,
                size,
                length,
            } => write!(
                f,
                "content range {start}..{} does not fit a {length}-byte file",
                start + size
            ),
            DataError::BadThing { offset, kind, size } => write!(
                f,
                "thing {kind} at {offset:#x} declares {size} bytes, which does not fit"
            ),
            DataError::BadPlayers { count, size } => {
                write!(f, "{count} player records do not fit {size} bytes")
            }
            DataError::BadName => write!(f, "a name is not valid UTF-8"),
        }
    }
}

/// One parsed layer container.
#[derive(Clone, Copy, Debug)]
pub struct Layer<'a> {
    /// Signature word (`THINGS` or `PLAYERS`).
    pub signature: u32,
    /// Record count from the extra header.
    pub count: u32,
    /// The content bytes, without header or trailer.
    pub content: &'a [u8],
}

impl<'a> Layer<'a> {
    /// Validate the container around `bytes` and return its content.
    pub fn parse(bytes: &'a [u8], expected: u32) -> Result<Layer<'a>, DataError> {
        if bytes.len() < FIXED_HEADER + CONTENT_TRAILER {
            return Err(DataError::TooShort);
        }
        let signature = u32_at(bytes, 0);
        if signature != expected {
            return Err(DataError::WrongSignature {
                expected,
                found: signature,
            });
        }
        let declared = u32_at(bytes, 0x08);
        if declared as usize != bytes.len() {
            return Err(DataError::LengthMismatch {
                declared,
                actual: bytes.len(),
            });
        }
        let extra = u32_at(bytes, 0x10) as usize;
        let start = FIXED_HEADER + extra + CONTENT_TRAILER;
        if start > bytes.len() {
            return Err(DataError::BadContent {
                start,
                size: 0,
                length: bytes.len(),
            });
        }
        let size = u32_at(bytes, start - 4) as usize;
        if start + size != bytes.len() {
            return Err(DataError::BadContent {
                start,
                size,
                length: bytes.len(),
            });
        }
        Ok(Layer {
            signature,
            count: u32_at(bytes, 0x14),
            content: &bytes[start..start + size],
        })
    }
}

/// The level file's entry trigger chain, the word the executable reads from
/// record 223 at payload `+0x1180` into `Level+0x12b4`.
///
/// `<Name>.kwd` is a level-definition container: signature 220, the usual
/// 28-byte extra header, then one record whose id and size are written in the
/// trailer at `0x30`/`0x34` and whose payload starts at `0x38`. Record 223 is
/// the level record. The word at `+0x1180` is a `Triggers.kld` condition id;
/// zero means the level has no entry chain. The paired `+0x1182` cadence is 4
/// in every shipped file and is the repeats byte the level tick passes to
/// `FUN_0050c000`.
///
/// Returns `None` for a file that is not a level record, or one too short to
/// hold the word.
pub fn level_entry(bytes: &[u8]) -> Option<u16> {
    if bytes.len() < FIXED_HEADER + CONTENT_TRAILER {
        return None;
    }
    if u32_at(bytes, 0) != LEVEL {
        return None;
    }
    let extra = u32_at(bytes, 0x10) as usize;
    let start = FIXED_HEADER.checked_add(extra)?.checked_add(CONTENT_TRAILER)?;
    if start > bytes.len() || u32_at(bytes, start - 8) != 223 {
        return None;
    }
    let size = u32_at(bytes, start - 4) as usize;
    if size <= 0x1182 || start + size > bytes.len() {
        return None;
    }
    u16_at(bytes, start + 0x1180)
}

/// A creature placed by the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreatureThing {
    /// Tile.
    pub at: (i32, i32),
    /// Experience level.
    pub level: u8,
    /// Hit points as a percentage of maximum.
    pub health: i32,
    /// Gold carried.
    pub gold: u16,
    /// `Creatures.kwd` id.
    pub creature_id: u8,
    /// Owning player id.
    pub player_id: u8,
    /// Behaviour flags.
    pub flags: u8,
    /// Condition node the creature's own trigger tree starts at, the word at
    /// +24. The original stores it as the behaviour's `TriggerRoot`
    /// (`+0x418`) and walks it every creature tick. Record 198 ends before
    /// this word, so a wild creature has none.
    pub trigger: u16,
}

/// A hero placed by the editor, with its objective.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GoodCreatureThing {
    /// The creature and its placement.
    pub creature: CreatureThing,
    /// Player the objective points at.
    pub objective_player: u8,
    /// Objective id, from the job table.
    pub objective: u8,
    /// Hero party id, or 255 for a standalone hero.
    pub party_id: u8,
}

/// A loose object in the dungeon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectThing {
    /// Tile.
    pub at: (i32, i32),
    /// Keeper spell the object grants, if any.
    pub keeper_spell_id: i32,
    /// Gold carried by the object.
    pub money: i32,
    /// `Objects.kwd` id. Rows 1-3 (`Gold`, `Gold Bag`, `Gold Pile 1`) are
    /// staged as loose gold, the crate rows as trap and door crates an imp
    /// hauls to the workshop; other rows are decoded and left for a later
    /// pass.
    pub object_id: u8,
    /// Owning player id.
    pub player_id: u8,
}

/// A room placed by the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomThing {
    /// Tile.
    pub at: (i32, i32),
    /// Initial room health.
    pub health: u16,
    /// `Terrain.kwd` room code.
    pub room_type: u8,
    /// Owning player id.
    pub player_id: u8,
}

/// One record of `Things.kld`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Thing {
    /// A loose object.
    Object(ObjectThing),
    /// A trap.
    Trap {
        /// Tile.
        at: (i32, i32),
        /// Charges.
        shots: u8,
        /// `Traps.kwd` id.
        trap_id: u8,
        /// Owning player id.
        player_id: u8,
    },
    /// A door.
    Door {
        /// Tile.
        at: (i32, i32),
        /// `Doors.kwd` id.
        door_id: u8,
        /// Owning player id.
        player_id: u8,
    },
    /// A waypoint or hero-gate marker.
    ActionPoint {
        /// First corner.
        start: (i32, i32),
        /// Second corner.
        end: (i32, i32),
        /// Action point id.
        id: u8,
        /// Trigger chain the point runs every tick, or 0 for none.
        trigger: u16,
        /// Flag byte.
        flags: u8,
        /// Author-facing name.
        name: String,
    },
    /// A neutral creature.
    NeutralCreature(CreatureThing),
    /// A good creature.
    GoodCreature(GoodCreatureThing),
    /// A Keeper creature.
    Creature(CreatureThing),
    /// A hero party.
    HeroParty {
        /// Party name.
        name: String,
        /// Party id.
        id: u8,
        /// Members.
        members: Vec<CreatureThing>,
    },
    /// A corpse.
    DeadBody {
        /// Tile.
        at: (i32, i32),
        /// Creature id.
        creature_id: u8,
        /// Owning player id.
        player_id: u8,
        /// Gold carried.
        gold: u16,
    },
    /// An effect generator.
    EffectGenerator {
        /// Tile.
        at: (i32, i32),
        /// Width in tiles.
        width: u16,
        /// Height in tiles.
        height: u16,
        /// Effect ids.
        effects: [u16; 4],
        /// Emission frequency.
        frequency: u8,
    },
    /// A placed room.
    Room(RoomThing),
    /// A camera bookmark.
    Camera,
    /// A record type this reader does not decode.
    Other(u32),
}

impl Thing {
    /// The keeper creature this record carries, if it is one.
    pub fn creature(&self) -> Option<&CreatureThing> {
        match self {
            Thing::Creature(creature) | Thing::NeutralCreature(creature) => Some(creature),
            Thing::GoodCreature(good) => Some(&good.creature),
            _ => None,
        }
    }
}

/// Every thing in a `Things.kld`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThingsFile {
    /// Records in file order.
    pub things: Vec<Thing>,
}

impl ThingsFile {
    /// Parse a `Things.kld`.
    pub fn parse(bytes: &[u8]) -> Result<ThingsFile, DataError> {
        let layer = Layer::parse(bytes, THINGS)?;
        let mut things = Vec::with_capacity(layer.count as usize);
        let mut at = 0usize;
        while at < layer.content.len() {
            if at + 8 > layer.content.len() {
                return Err(DataError::BadThing {
                    offset: at,
                    kind: 0,
                    size: 0,
                });
            }
            let kind = u32_at(layer.content, at);
            let size = u32_at(layer.content, at + 4) as usize;
            let start = at + 8;
            let end = start.checked_add(size).ok_or(DataError::BadThing {
                offset: at,
                kind,
                size: size as u32,
            })?;
            if end > layer.content.len() {
                return Err(DataError::BadThing {
                    offset: at,
                    kind,
                    size: size as u32,
                });
            }
            things.push(decode(kind, &layer.content[start..end]));
            at = end;
        }
        Ok(ThingsFile { things })
    }

    /// The keeper creatures owned by `player`.
    pub fn creatures_of(&self, player: i8) -> impl Iterator<Item = &CreatureThing> {
        self.things.iter().filter_map(move |thing| match thing {
            Thing::Creature(creature) if creature.player_id as i8 == player => Some(creature),
            _ => None,
        })
    }

    /// The free-roaming creatures the map places (record 198).
    pub fn neutral_creatures(&self) -> impl Iterator<Item = &CreatureThing> {
        self.things.iter().filter_map(|thing| match thing {
            Thing::NeutralCreature(creature) => Some(creature),
            _ => None,
        })
    }

    /// The good creatures, including party members.
    /// The good creatures the map places on the floor, one thing each.
    ///
    /// A hero party is *not* flattened into this list. Its members carry
    /// positions of `(0, 0)` — the editor records the party and its members at
    /// the origin and places the group when a trigger spawns it — so flattening
    /// them dropped the whole party on the map's corner as inert heroes. Level
    /// 6 put 49 of its 77 heroes there. Parties are staged separately (see
    /// `Script::parties`) and arrive through `spawn_party`.
    pub fn good_creatures(&self) -> Vec<GoodCreatureThing> {
        self.things
            .iter()
            .filter_map(|thing| match thing {
                Thing::GoodCreature(good) => Some(*good),
                _ => None,
            })
            .collect()
    }
}

fn decode(kind: u32, body: &[u8]) -> Thing {
    let at = |body: &[u8]| (i32_at(body, 0).unwrap_or(0), i32_at(body, 4).unwrap_or(0));
    match kind {
        194 if body.len() >= 24 => Thing::Object(ObjectThing {
            at: at(body),
            keeper_spell_id: i32_at(body, 12).unwrap_or(0),
            money: i32_at(body, 16).unwrap_or(0),
            object_id: body[22],
            player_id: body[23],
        }),
        195 if body.len() >= 16 => Thing::Trap {
            at: at(body),
            shots: body[12],
            trap_id: body[13],
            player_id: body[14],
        },
        196 if body.len() >= 20 => Thing::Door {
            at: at(body),
            door_id: body[14],
            player_id: body[15],
        },
        197 if body.len() >= 56 => {
            let name_end = body[24..56]
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(32);
            Thing::ActionPoint {
                start: at(body),
                end: (i32_at(body, 8).unwrap_or(0), i32_at(body, 12).unwrap_or(0)),
                flags: body[18],
                trigger: u16_at(body, 20).unwrap_or(0),
                id: body[22],
                name: String::from_utf8_lossy(&body[24..24 + name_end]).into_owned(),
            }
        }
        198 if body.len() >= 24 => Thing::NeutralCreature(CreatureThing {
            at: at(body),
            gold: u16_at(body, 12).unwrap_or(0),
            level: body[14],
            flags: body[15],
            health: i32_at(body, 16).unwrap_or(100),
            creature_id: body[22],
            player_id: 0,
            trigger: 0,
        }),
        199 if body.len() >= 32 => {
            let creature = CreatureThing {
                at: at(body),
                gold: u16_at(body, 12).unwrap_or(0),
                level: body[14],
                flags: body[15],
                health: i32_at(body, 20).unwrap_or(100),
                creature_id: body[28],
                player_id: 0,
                trigger: u16_at(body, 24).unwrap_or(0),
            };
            Thing::GoodCreature(GoodCreatureThing {
                creature,
                objective_player: body[26],
                objective: body[27],
                party_id: 255,
            })
        }
        200 if body.len() >= 28 => Thing::Creature(CreatureThing {
            at: at(body),
            gold: u16_at(body, 12).unwrap_or(0),
            level: body[14],
            flags: body[15],
            health: i32_at(body, 16).unwrap_or(100),
            creature_id: body[26],
            player_id: body[27],
            trigger: u16_at(body, 24).unwrap_or(0),
        }),
        201 if body.len() >= 42 => {
            let name_end = body[..32].iter().position(|byte| *byte == 0).unwrap_or(32);
            let mut members = Vec::new();
            let mut offset = 43;
            while offset + 32 <= body.len() {
                members.push(CreatureThing {
                    at: (
                        i32_at(body, offset).unwrap_or(0),
                        i32_at(body, offset + 4).unwrap_or(0),
                    ),
                    gold: u16_at(body, offset + 12).unwrap_or(0),
                    level: body[offset + 14],
                    flags: body[offset + 15],
                    health: i32_at(body, offset + 20).unwrap_or(100),
                    creature_id: body[offset + 28],
                    player_id: 0,
                    trigger: u16_at(body, offset + 24).unwrap_or(0),
                });
                offset += 32;
            }
            Thing::HeroParty {
                name: String::from_utf8_lossy(&body[..name_end]).into_owned(),
                id: body[34],
                members,
            }
        }
        202 if body.len() >= 16 => Thing::DeadBody {
            at: at(body),
            gold: u16_at(body, 12).unwrap_or(0),
            creature_id: body[14],
            player_id: body[15],
        },
        203 if body.len() >= 36 => Thing::EffectGenerator {
            at: at(body),
            width: u16_at(body, 16).unwrap_or(0),
            height: u16_at(body, 18).unwrap_or(0),
            effects: [
                u16_at(body, 20).unwrap_or(0),
                u16_at(body, 22).unwrap_or(0),
                u16_at(body, 24).unwrap_or(0),
                u16_at(body, 26).unwrap_or(0),
            ],
            frequency: body[28],
        },
        204 if body.len() >= 20 => Thing::Room(RoomThing {
            at: at(body),
            health: u16_at(body, 16).unwrap_or(0),
            room_type: body[18],
            player_id: body[19],
        }),
        205 => Thing::Camera,
        other => Thing::Other(other),
    }
}

/// Length of the computer player's AI settings block in a `Players.kld`
/// record.
///
/// The level record applier `0x512d00` copies 0x27 dwords and one word
/// (158 bytes) from the record's offset 8 into the player's AI object and
/// hands that block to the settings applier `0x4ed3b0`, which reads source
/// offsets 0x00 through 0x9d. The block therefore ends exactly 158 bytes
/// later, at record offset 0xa6, where the trigger id begins.
pub const AI_SETTINGS_LEN: usize = 158;

/// The four AI policy bytes at the end of a player's shipped AI settings
/// block, decoded through the settings applier `0x4ed3b0`.
///
/// The applier reads the block's last four bytes (0x9a..0x9d) into four
/// settings, and the debug dump at `0x4f8e00` names those settings at the
/// destination offsets: bits 17..18 of `+0x4ae`, byte `+0x4c1`, byte
/// `+0x4d1` and bits 28..29 of `+0x4b2`. Every scripted player whose AI flag
/// is set carries one of a handful of tuples, and the tuple tracks the
/// personality byte at record offset 8, which is the first byte of the same
/// block.
///
/// Two of the four have a recovered reader. `+0x4ae` bits 17..18 are the
/// gate at `0x4f59af`: the planner rolls `random % 3` and skips the step when
/// the roll is below the setting, so the shipped 0/1/2 means 0, 1/3 or 2/3.
/// `+0x4b2` bits 28..29 drive the switch at `0x4f5221`, whose shipped values
/// 0 and 1 select different responses to an imprisoned creature (2 and 3 are
/// handled but ship nowhere). The other two bytes, `+0x4c1` and `+0x4d1`,
/// are written, folded into the settings checksum at `0x4f85ba` and printed
/// by the dump, but no shipped instruction branches on either value, so the
/// port carries them without acting on them. The rival research assignment
/// rolls the first setting's gate, and the rival imprisoned-creature policy
/// now runs the decoded fourth switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AiPolicy {
    /// The four shipped bytes, in record order.
    pub raw: [u8; 4],
    /// `ProbabilityOfMovingCreatureForResearch` (block byte `0x9a`, low two
    /// bits); 0..=2 in every shipped row.
    pub probability_of_moving_creature_for_research: u8,
    /// `SpecialSearchChance` (block byte `0x9b`); 0 or 1 shipped.
    pub special_search_chance: u8,
    /// `SpecialFindChance` (block byte `0x9c`); 0, 20, 50 or 90 shipped.
    pub special_find_chance: u8,
    /// `ImprisonedCreatureAction` (block byte `0x9d`, low two bits); 0..=2
    /// shipped.
    pub imprisoned_creature_action: u8,
}

/// Length of one row of the principal AI personality table at `0x65ee48`.
///
/// The settings applier `0x4ed8c0` steps the table by 22 bytes per AI
/// personality (`leva eax,[edi+edi*4]; lea eax,[edi+eax*2]; shl eax,1`), and
/// reads bytes 0, 1, 5, 9..11, 15..21; bytes 2..4, 6..8 and 12..14 are
/// padding the applier never reads. Nine rows ship (personality 0..8); the
/// bytes after them belong to a different table.
pub const AI_PERSONALITY_LEN: usize = 22;
/// Number of shipped AI personality rows.
pub const AI_PERSONALITY_COUNT: usize = 9;

/// One row of the principal per-personality AI table at `0x65ee48`.
///
/// Field names are the ones the executable's own player dump prints for the
/// destination fields the applier writes each byte to. Two bytes land in
/// `+0x4ae`/`+0x4b2` bitfields whose dump names are recorded here as well.
/// The remaining per-personality tables (12- and 31-byte rows after this one)
/// are separate arrays the same applier reads; they are not modelled yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AiPersonalityProfile {
    /// The raw shipped row.
    pub raw: [u8; AI_PERSONALITY_LEN],
    /// `MinimumRandomTimeBeforePlacingReseachedRoom` (spelling from the dump).
    pub minimum_random_time_before_placing_researched_room: u8,
    /// `+0x4ae` bit 0. The dump's name for this bit is not recovered.
    pub flag_0: bool,
    /// Padding bytes 2..4.
    pub reserved_2_4: [u8; 3],
    /// `+0x4ae` bit 1. The dump's name for this bit is not recovered.
    pub flag_1: bool,
    /// Padding bytes 6..8.
    pub reserved_6_8: [u8; 3],
    /// `DefaultRoomSize`.
    pub default_room_size: u8,
    /// `+0x4ae` bits 2..5: `TilesLeftBetweenRooms`.
    pub tiles_left_between_rooms: u8,
    /// `+0x4b2` bit 7: `SellRecentlyTakenOverRoom`.
    pub sell_recently_taken_over_room: bool,
    /// Padding bytes 12..14.
    pub reserved_12_14: [u8; 3],
    /// `+0x4ae` bit 6: `PlaceRoomsNextToIdeal`.
    pub place_rooms_next_to_ideal: bool,
    /// `BuildLostRoomAfterMinimumTime`.
    pub build_lost_room_after_minimum_time: u8,
    /// `+0x4b2` bits 8..9: `CorridorStyle`.
    pub corridor_style: u8,
    /// `+0x4ae` bits 7..8: `BuildNewRoomWhenMoreSpaceRequired`.
    pub build_new_room_when_more_space_required: u8,
    /// `NeutralRoomRangeFromHeart`.
    pub neutral_room_range_from_heart: u8,
    /// `NeutralRoomRangeFromClaimedArea`.
    pub neutral_room_range_from_claimed_area: u8,
    /// `Flexibility`.
    pub flexibility: u8,
}

impl AiPersonalityProfile {
    /// Decode a shipped row the way `0x4ed8c0` distributes it.
    pub const fn from_bytes(raw: [u8; AI_PERSONALITY_LEN]) -> AiPersonalityProfile {
        AiPersonalityProfile {
            raw,
            minimum_random_time_before_placing_researched_room: raw[0],
            flag_0: raw[1] & 1 != 0,
            reserved_2_4: [raw[2], raw[3], raw[4]],
            flag_1: raw[5] & 1 != 0,
            reserved_6_8: [raw[6], raw[7], raw[8]],
            default_room_size: raw[9],
            tiles_left_between_rooms: raw[10] & 0x0f,
            sell_recently_taken_over_room: raw[11] & 1 != 0,
            reserved_12_14: [raw[12], raw[13], raw[14]],
            place_rooms_next_to_ideal: raw[15] & 1 != 0,
            build_lost_room_after_minimum_time: raw[16],
            corridor_style: raw[17] & 0x03,
            build_new_room_when_more_space_required: raw[18] & 0x03,
            neutral_room_range_from_heart: raw[19],
            neutral_room_range_from_claimed_area: raw[20],
            flexibility: raw[21],
        }
    }
}

/// The nine shipped [`AiPersonalityProfile`] rows, in personality order.
///
/// Copied verbatim from `DKII.exe` file offset `0x25ca48` (virtual address
/// `0x65ee48`). Personality is `Player::ai_type`, so a shipped player with
/// type 0 uses row 0.
pub const AI_PERSONALITIES: [[u8; AI_PERSONALITY_LEN]; AI_PERSONALITY_COUNT] = [
    [0, 0, 0, 0, 0, 1, 0, 0, 0, 25, 2, 0, 0, 0, 0, 0, 0, 1, 0, 25, 4, 0],
    [15, 0, 0, 0, 0, 0, 0, 0, 0, 16, 1, 0, 0, 0, 0, 0, 0, 0, 0, 20, 3, 0],
    [30, 0, 0, 0, 0, 0, 0, 0, 0, 9, 0, 0, 0, 0, 0, 1, 0, 0, 1, 40, 5, 0],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 25, 1, 0, 0, 0, 0, 0, 0, 1, 0, 25, 3, 0],
    [15, 0, 0, 0, 0, 0, 0, 0, 0, 16, 1, 0, 0, 0, 0, 0, 0, 0, 0, 20, 3, 0],
    [30, 0, 0, 0, 0, 0, 0, 0, 0, 12, 1, 0, 0, 0, 0, 1, 0, 2, 1, 15, 3, 0],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 25, 1, 0, 0, 0, 0, 0, 0, 2, 0, 8, 2, 0],
    [15, 0, 0, 0, 0, 0, 0, 0, 0, 16, 1, 0, 0, 0, 0, 1, 0, 2, 0, 8, 2, 0],
    [30, 0, 0, 0, 0, 0, 0, 0, 0, 12, 1, 0, 0, 0, 0, 1, 0, 0, 1, 5, 1, 0],
];

/// The shipped job icon names, in the order the executable stores them from
/// file offset `0x29840d` (virtual address `0x69aa0d`), 69 bytes apart.
///
/// Job ids are the indices into this array: id 0 is idle, and the job chooser
/// at `0x4eded0` reads ids 1..15 from the player's priority table and 16..24
/// literally. The correspondence is inferred from order, and corroborated by
/// the chooser always skipping ids 5, 8, 9 and 17: those are `Busy`,
/// `Fighting`, `Gambling` and `Researching`, all jobs that another path
/// assigns, and the campaign default job order omits exactly id 5. `Total` is
/// an aggregate icon, and ids 22..24 have no icon in this list.
pub const AI_JOB_NAMES: [&str; 22] = [
    "Idle",
    "Fight",
    "Busy",
    "Arming_Trap",
    "Blank",
    "Busy",
    "Claiming",
    "Digging",
    "Fighting",
    "Gambling",
    "Getting_Item",
    "Idle",
    "Imprisoned",
    "Manufacturing",
    "Mining_Gold",
    "Praying",
    "Reinforcing",
    "Researching",
    "Sleeping",
    "Tortured",
    "Total",
    "Training",
];

/// The job ids the chooser at `0x4eded0` never picks (`cmp bl,0x8`,
/// `0x11`, `0x5`, `0x9`), in the order it tests them.
pub const AI_JOB_SKIPPED: [u8; 4] = [8, 17, 5, 9];

/// The last job id the chooser's loop can produce (`cmp al,0x18`).
pub const AI_JOB_MAX: u8 = 24;

/// The shipped icon name for a job id, if this list has one.
pub fn ai_job_name(id: u8) -> Option<&'static str> {
    AI_JOB_NAMES.get(id as usize).copied()
}

/// Length of the AI job-order table inside the 158-byte settings block.
///
/// The applier `0x4ed3b0` copies block bytes `0x1b..0x29` into the player's
/// `+0x4c2..+0x4d0` (`0x4ed497`), and the job chooser `0x4eded0` walks that
/// table in order, reading each byte as a job id and taking the first job the
/// player can currently run. The bytes are therefore a 15-entry priority
/// order, not weights: the campaign default is `1, 2, 3, 4, 6, 7, 8, 9, 10,
/// 11, 12, 13, 14, 15, 16` (job id 5 omitted), and the shipped files carry
/// eight distinct permutations over 224 records. What each job id names is
/// the remaining unknown; the order itself is shipped data.
pub const AI_JOB_ORDER_LEN: usize = 15;
/// Offset of [`AI_JOB_ORDER_LEN`] in the settings block.
pub const AI_JOB_ORDER_OFFSET: usize = 0x1b;

impl AiPolicy {
    /// Decode the four bytes the way the shipped settings applier does.
    pub const fn from_bytes(raw: [u8; 4]) -> AiPolicy {
        AiPolicy {
            raw,
            probability_of_moving_creature_for_research: raw[0] & 3,
            special_search_chance: raw[1],
            special_find_chance: raw[2],
            imprisoned_creature_action: raw[3] & 3,
        }
    }
}

/// One player's setup, from `Players.kld`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Player {
    /// Player id: 1 good, 2 neutral, 3 the human Keeper in the campaign,
    /// 4 and up computer keepers.
    pub id: i8,
    /// Author-facing name, `Player` for the human in the campaign.
    pub name: String,
    /// Gold in the treasury when the level begins.
    pub starting_gold: u32,
    /// Mana when the level begins.
    pub starting_mana: u32,
    /// Whether the computer plays this player.
    pub is_ai: bool,
    /// Computer personality.
    pub ai_type: u8,
    /// The four AI policy bytes 43 bytes before the end of the record, kept
    /// exactly as shipped. The campaign's default is `(0, 1, 90, 0)`; every
    /// shipped tuple has 0/1/2 in the first byte, 0/1 in the second, one of
    /// 0/20/50/90 in the third, and 0/1/2 in the fourth, while non-AI rows
    /// are all zero. See [`AiPolicy`] for the settings they name.
    pub ai_policy: [u8; 4],
    /// The whole shipped AI settings block, record offsets 8..166, kept
    /// byte for byte. Its first byte is [`Player::ai_type`] and its last four
    /// are [`Player::ai_policy`]. The shipped applier `0x4ed3b0` maps the
    /// rest to named fields (room style, trap and door preferences, spell
    /// preferences, threat ratios and so on); the port carries it as data
    /// for a future AI.
    pub ai_settings: [u8; AI_SETTINGS_LEN],
    /// The player's trigger chain, the `Players.kld` record's word 39 bytes
    /// before its end. The original copies it into the player's slot in the
    /// 24-chain table at `Level+0x30b0`; zero means the player has none.
    pub trigger: u16,
}

impl Player {
    /// Decode the four policy bytes through the shipped settings applier.
    pub const fn ai_policy(&self) -> AiPolicy {
        AiPolicy::from_bytes(self.ai_policy)
    }

    /// The player's shipped AI personality row, or `None` for a personality
    /// id the table does not have.
    pub fn ai_personality(&self) -> Option<AiPersonalityProfile> {
        AI_PERSONALITIES
            .get(self.ai_type as usize)
            .copied()
            .map(AiPersonalityProfile::from_bytes)
    }

    /// The player's shipped AI job order: job ids from most to least
    /// preferred, as the job chooser `0x4eded0` walks them.
    pub fn ai_job_order(&self) -> [u8; AI_JOB_ORDER_LEN] {
        let mut order = [0u8; AI_JOB_ORDER_LEN];
        order.copy_from_slice(
            &self.ai_settings[AI_JOB_ORDER_OFFSET..AI_JOB_ORDER_OFFSET + AI_JOB_ORDER_LEN],
        );
        order
    }
}

/// Every player in a `Players.kld`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayersFile {
    /// Records in file order.
    pub players: Vec<Player>,
}

impl PlayersFile {
    /// Parse a `Players.kld`.
    pub fn parse(bytes: &[u8]) -> Result<PlayersFile, DataError> {
        let layer = Layer::parse(bytes, PLAYERS)?;
        let count = layer.count as usize;
        if count == 0 || layer.content.len() % count != 0 {
            return Err(DataError::BadPlayers {
                count: layer.count,
                size: layer.content.len(),
            });
        }
        let stride = layer.content.len() / count;
        if stride < 70 {
            return Err(DataError::BadPlayers {
                count: layer.count,
                size: layer.content.len(),
            });
        }
        let mut players = Vec::with_capacity(count);
        for index in 0..count {
            let record = &layer.content[index * stride..(index + 1) * stride];
            let name_end = record[stride - 32..]
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(32);
            let name =
                String::from_utf8_lossy(&record[stride - 32..stride - 32 + name_end]).into_owned();
            let mut ai_settings = [0u8; AI_SETTINGS_LEN];
            if let Some(block) = record.get(8..8 + AI_SETTINGS_LEN) {
                ai_settings.copy_from_slice(block);
            }
            players.push(Player {
                id: record[stride - 37] as i8,
                name,
                starting_gold: u32_opt(record, 0).unwrap_or(0),
                // `startMana` sits 59 bytes before the end of the record:
                // after it come explore radii, the build rectangle, the AI
                // policies, trigger id, player id, two camera words and the
                // 32-byte name.
                starting_mana: u32_opt(record, stride - 59).unwrap_or(0),
                is_ai: u32_opt(record, 4).unwrap_or(0) != 0,
                ai_type: record.get(8).copied().unwrap_or(0),
                ai_policy: [
                    record[stride - 43],
                    record[stride - 42],
                    record[stride - 41],
                    record[stride - 40],
                ],
                ai_settings,
                trigger: u16_at(record, stride - 39).unwrap_or(0),
            });
        }
        Ok(PlayersFile { players })
    }


    /// The human Keeper.
    ///
    /// Campaign levels name the human `Player`; the good and neutral players
    /// are called `Good Player` and `Neutral Player`. Player 3 is the human
    /// whenever that name is absent.
    pub fn human(&self) -> Option<&Player> {
        self.players
            .iter()
            .find(|player| player.name.eq_ignore_ascii_case("Player"))
            .or_else(|| self.players.iter().find(|player| player.id == 3))
            .or_else(|| self.players.iter().find(|player| !player.is_ai))
    }

    /// The computer Keepers, in file order.
    ///
    /// Ids 1 and 2 are the Good and Neutral Players and id 3 is the campaign's
    /// human; every id past those is a rival dungeon. Level 8 names its rival
    /// `Keeper 2` without setting the AI flag, so the id is what makes a
    /// player a rival, not the flag.
    pub fn keepers(&self) -> impl Iterator<Item = &Player> {
        self.players.iter().filter(|player| player.id >= 4)
    }
}

/// `Creatures.kwd` name for a creature id.
pub fn creature_name(id: u8) -> Option<&'static str> {
    CREATURE_NAMES.get(id.checked_sub(1)? as usize).copied()
}

/// Whether a good creature id is a named lord or king.
pub fn is_lord(id: u8) -> bool {
    matches!(id, 2 | 21 | 26 | 29 | 31)
}

/// Map a `Creatures.kwd` id to a Keeper creature type.
pub fn keeper_creature(id: u8) -> Option<CreatureKind> {
    Some(match id {
        1 => CreatureKind::Imp,
        3 | 41 => CreatureKind::BileDemon,
        4 | 38 => CreatureKind::Mistress,
        5 | 34 => CreatureKind::Warlock,
        6 | 36 => CreatureKind::DarkElf,
        7 | 33 => CreatureKind::Goblin,
        8 | 42 => CreatureKind::Vampire,
        9 | 37 => CreatureKind::Skeleton,
        10 | 35 => CreatureKind::Troll,
        11 | 39 => CreatureKind::Salamander,
        27 => CreatureKind::Horny,
        22 | 43 => CreatureKind::BlackKnight,
        23 | 44 => CreatureKind::DarkAngel,
        _ => return None,
    })
}

/// Map a `Creatures.kwd` id to a hero type.
///
/// The named lords have no separate hero type in the core, so they become the
/// closest one: a prince or king fights like a Knight. Firefly, Rogue and
/// their Unique variants have their own kinds.
pub fn hero_kind(id: u8) -> Option<HeroKind> {
    Some(match id {
        2 | 13 | 21 | 26 | 28 | 29 | 31 => HeroKind::Knight,
        12 | 32 => HeroKind::Firefly,
        20 => HeroKind::Fairy,
        14 => HeroKind::Dwarf,
        15 => HeroKind::Giant,
        16 => HeroKind::Wizard,
        17 => HeroKind::ElvenArcher,
        18 => HeroKind::Thief,
        24 | 40 => HeroKind::Rogue,
        19 => HeroKind::Monk,
        22 => HeroKind::BlackKnight,
        25 | 30 => HeroKind::Guard,
        _ => return None,
    })
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn u32_opt(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn i32_at(bytes: &[u8], offset: usize) -> Option<i32> {
    u32_opt(bytes, offset).map(|value| value as i32)
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(signature: u32, count: u32, content: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0u8; 0x38];
        bytes[0..4].copy_from_slice(&signature.to_le_bytes());
        bytes[4..8].copy_from_slice(&4u32.to_le_bytes());
        let size = (0x38 + content.len()) as u32;
        bytes[8..12].copy_from_slice(&size.to_le_bytes());
        bytes[12..16].copy_from_slice(&(signature + 1).to_le_bytes());
        bytes[16..20].copy_from_slice(&28u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&count.to_le_bytes());
        bytes[24..28].copy_from_slice(&1u32.to_le_bytes());
        bytes[0x30..0x34].copy_from_slice(&(signature + 2).to_le_bytes());
        bytes[0x34..0x38].copy_from_slice(&(content.len() as u32).to_le_bytes());
        bytes.extend_from_slice(content);
        bytes
    }

    #[test]
    fn reads_the_level_entry_word() {
        let mut payload = vec![0u8; 0x1184];
        payload[0x1180..0x1182].copy_from_slice(&89u16.to_le_bytes());
        let mut bytes = vec![0u8; 0x38];
        bytes[0..4].copy_from_slice(&LEVEL.to_le_bytes());
        bytes[4..8].copy_from_slice(&4u32.to_le_bytes());
        let size = (0x38 + payload.len()) as u32;
        bytes[8..12].copy_from_slice(&size.to_le_bytes());
        bytes[16..20].copy_from_slice(&28u32.to_le_bytes());
        bytes[0x30..0x34].copy_from_slice(&223u32.to_le_bytes());
        bytes[0x34..0x38].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&payload);
        assert_eq!(level_entry(&bytes), Some(89));
        // A container that is not a level record has no entry word.
        assert_eq!(level_entry(&container(THINGS, 0, &[])), None);
    }

    #[test]
    fn reads_a_keeper_creature() {
        let mut body = vec![0u8; 28];
        body[0..4].copy_from_slice(&16i32.to_le_bytes());
        body[4..8].copy_from_slice(&30i32.to_le_bytes());
        body[14] = 2; // level
        body[15] = 1; // flags
        body[16..20].copy_from_slice(&100i32.to_le_bytes());
        body[24..26].copy_from_slice(&0x1234u16.to_le_bytes()); // trigger root
        body[26] = 7; // Goblin
        body[27] = 3; // human player
        let mut content = Vec::new();
        content.extend_from_slice(&200u32.to_le_bytes());
        content.extend_from_slice(&28u32.to_le_bytes());
        content.extend_from_slice(&body);
        let file = ThingsFile::parse(&container(THINGS, 1, &content)).unwrap();
        let creature = file.things[0].creature().copied().unwrap();
        assert_eq!(creature.at, (16, 30));
        assert_eq!(creature.level, 2);
        assert_eq!(creature.creature_id, 7);
        assert_eq!(creature.player_id, 3);
        assert_eq!(creature.health, 100);
        assert_eq!(creature.trigger, 0x1234);
    }

    #[test]
    fn reads_players_and_finds_the_human() {
        let mut content = vec![0u8; 205 * 2];
        // Player 3, named Player, 16000 gold.
        content[0..4].copy_from_slice(&16000u32.to_le_bytes());
        content[205 - 39..205 - 37].copy_from_slice(&1u16.to_le_bytes());
        content[205 - 37] = 3;
        content[205 - 32..205 - 26].copy_from_slice(b"Player");
        // Player 1, an AI named Malachai.
        content[205..209].copy_from_slice(&3000u32.to_le_bytes());
        content[205 + 4..205 + 8].copy_from_slice(&1u32.to_le_bytes());
        content[205 + 205 - 43..205 + 205 - 39].copy_from_slice(&[0, 1, 90, 0]);
        content[205 + 205 - 37] = 1;
        content[205 + 205 - 32..205 + 205 - 24].copy_from_slice(b"Malachai");
        let file = PlayersFile::parse(&container(PLAYERS, 2, &content)).unwrap();
        assert_eq!(file.players.len(), 2);
        let human = file.human().unwrap();
        assert_eq!(human.id, 3);
        assert_eq!(human.starting_gold, 16000);
        assert_eq!(human.trigger, 1);
        assert!(file.players[1].is_ai);
        assert_eq!(file.players[1].ai_policy, [0, 1, 90, 0]);
        let policy = file.players[1].ai_policy();
        assert_eq!(policy.raw, [0, 1, 90, 0]);
        assert_eq!(policy.probability_of_moving_creature_for_research, 0);
        assert_eq!(policy.special_search_chance, 1);
        assert_eq!(policy.special_find_chance, 90);
        assert_eq!(policy.imprisoned_creature_action, 0);
        // The block runs from record 8 to 166, so its last four bytes are
        // the policy bytes, and its first byte is the AI personality.
        assert_eq!(file.players[1].ai_settings.len(), AI_SETTINGS_LEN);
        assert_eq!(
            &file.players[1].ai_settings[AI_SETTINGS_LEN - 4..],
            &[0, 1, 90, 0]
        );
        assert_eq!(file.players[1].ai_settings[0], file.players[1].ai_type);
        // The applier copies block 0x1b..0x29 into the player's job table, so
        // it reads back through `ai_job_order` unchanged.
        content[205 + 8 + AI_JOB_ORDER_OFFSET..205 + 8 + AI_JOB_ORDER_OFFSET + AI_JOB_ORDER_LEN]
            .copy_from_slice(&[1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
        let file = PlayersFile::parse(&container(PLAYERS, 2, &content)).unwrap();
        assert_eq!(
            file.players[1].ai_job_order(),
            [1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
        );
    }

    #[test]
    fn decodes_the_shipped_personality_rows() {
        let default = AiPersonalityProfile::from_bytes(AI_PERSONALITIES[0]);
        assert_eq!(default.raw, AI_PERSONALITIES[0]);
        assert_eq!(default.minimum_random_time_before_placing_researched_room, 0);
        assert!(!default.flag_0);
        assert!(default.flag_1);
        assert_eq!(default.default_room_size, 25);
        assert_eq!(default.tiles_left_between_rooms, 2);
        assert!(!default.sell_recently_taken_over_room);
        assert!(!default.place_rooms_next_to_ideal);
        assert_eq!(default.corridor_style, 1);
        assert_eq!(default.build_new_room_when_more_space_required, 0);
        assert_eq!(default.neutral_room_range_from_heart, 25);
        assert_eq!(default.neutral_room_range_from_claimed_area, 4);
        assert_eq!(default.flexibility, 0);

        let aggressive = AiPersonalityProfile::from_bytes(AI_PERSONALITIES[2]);
        assert_eq!(aggressive.minimum_random_time_before_placing_researched_room, 30);
        assert_eq!(aggressive.default_room_size, 9);
        assert!(aggressive.place_rooms_next_to_ideal);
        assert_eq!(aggressive.build_new_room_when_more_space_required, 1);
        assert_eq!(aggressive.neutral_room_range_from_heart, 40);
        assert_eq!(aggressive.neutral_room_range_from_claimed_area, 5);

        // Every row is distinct except the pair the executable shares.
        assert_eq!(AI_PERSONALITIES.len(), 9);
        assert_eq!(AI_PERSONALITIES[1], AI_PERSONALITIES[4]);
    }

    #[test]
    fn job_names_follow_the_icon_table() {
        assert_eq!(ai_job_name(0), Some("Idle"));
        assert_eq!(ai_job_name(5), Some("Busy"));
        assert_eq!(ai_job_name(7), Some("Digging"));
        assert_eq!(ai_job_name(8), Some("Fighting"));
        assert_eq!(ai_job_name(9), Some("Gambling"));
        assert_eq!(ai_job_name(13), Some("Manufacturing"));
        assert_eq!(ai_job_name(17), Some("Researching"));
        assert_eq!(ai_job_name(21), Some("Training"));
        assert_eq!(ai_job_name(22), None);
        // The ids the chooser skips are the non-work states in this list.
        for id in AI_JOB_SKIPPED {
            assert!(ai_job_name(id).is_some(), "id {id}");
        }
        assert_eq!(AI_JOB_MAX, 24);
        // The campaign default omits id 5, and id 5 is `Busy`.
        let default_order = [1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        assert!(!default_order.contains(&5));
        assert_eq!(ai_job_name(5), Some("Busy"));
    }

    #[test]
    fn rejects_a_wrong_signature() {
        let bytes = container(THINGS, 0, &[]);
        assert!(matches!(
            PlayersFile::parse(&bytes).unwrap_err(),
            DataError::WrongSignature { .. }
        ));
    }

    #[test]
    fn every_shipped_id_has_a_name_and_mapping() {
        assert_eq!(CREATURE_NAMES.len(), 44);
        assert_eq!(creature_name(1), Some("Imp"));
        assert_eq!(creature_name(44), Some("Unique Dark Angel"));
        assert_eq!(creature_name(0), None);
        assert_eq!(creature_name(45), None);
        assert_eq!(keeper_creature(1), Some(CreatureKind::Imp));
        assert_eq!(keeper_creature(27), Some(CreatureKind::Horny));
        assert_eq!(keeper_creature(44), Some(CreatureKind::DarkAngel));
        assert_eq!(hero_kind(13), Some(HeroKind::Knight));
        assert_eq!(hero_kind(12), Some(HeroKind::Firefly));
        assert_eq!(hero_kind(32), Some(HeroKind::Firefly));
        assert_eq!(hero_kind(24), Some(HeroKind::Rogue));
        assert_eq!(hero_kind(40), Some(HeroKind::Rogue));
        assert_eq!(hero_kind(20), Some(HeroKind::Fairy));
        assert!(is_lord(21));
    }
}
