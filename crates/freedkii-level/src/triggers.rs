//! Reader for `Triggers.kld`, the level scripting tree.
//!
//! Each record is a node with a 16-byte payload:
//!
//! ```text
//! 0x00  u32  node tag            213 generic condition, 214 action
//! 0x04  u32  payload size        16 in every shipped record
//! 0x08       payload
//!             +0   u8[8]         type-specific parameters
//!             +8   u16 id
//!             +10  u16 next     sibling
//!             +12  u16 child    first child
//!             +14  u8  type     condition target / action type
//!             +15  u8  repeats  255 = forever
//! ```
//!
//! The header says how many conditions and actions to expect: `0x14` is the
//! generic count, `0x18` the action count. The content runs from `0x3C` to the
//! end of the file. A generic node fires when its condition holds, runs its
//! child chain, then follows `next`; actions are leaves with siblings.
//!
//! Parameter layouts are the ones the original reads, recovered from the
//! shipped tables and the editor's own structure definitions.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// Signature of `Triggers.kld`.
pub const TRIGGERS: u32 = 210;
/// Node tag of a generic condition.
pub const GENERIC: u32 = 213;
/// Node tag of an action.
pub const ACTION: u32 = 214;

/// A condition target (the `type` byte of a generic node).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TriggerTarget(pub u8);

impl TriggerTarget {
    /// No condition.
    pub const NONE: TriggerTarget = TriggerTarget(0);
    /// A level flag.
    pub const FLAG: TriggerTarget = TriggerTarget(1);
    /// A level timer, in seconds.
    pub const TIMER: TriggerTarget = TriggerTarget(2);
    /// A creature event.
    pub const CREATURE_CREATED: TriggerTarget = TriggerTarget(3);
    /// A creature event.
    pub const CREATURE_KILLED: TriggerTarget = TriggerTarget(4);
    /// A creature event.
    pub const CREATURE_DYING: TriggerTarget = TriggerTarget(16);
    /// This player's creature count.
    pub const PLAYER_CREATURES: TriggerTarget = TriggerTarget(19);
    /// This player's happy creature count.
    pub const PLAYER_HAPPY_CREATURES: TriggerTarget = TriggerTarget(20);
    /// This player's angry creature count.
    pub const PLAYER_ANGRY_CREATURES: TriggerTarget = TriggerTarget(21);
    /// This player's room slab count.
    pub const PLAYER_ROOM_SLABS: TriggerTarget = TriggerTarget(24);
    /// This player's room count.
    pub const PLAYER_ROOMS: TriggerTarget = TriggerTarget(25);
    /// This player's room size.
    pub const PLAYER_ROOM_SIZE: TriggerTarget = TriggerTarget(26);
    /// This player's gold.
    pub const PLAYER_GOLD: TriggerTarget = TriggerTarget(30);
    /// This player's mined gold.
    pub const PLAYER_GOLD_MINED: TriggerTarget = TriggerTarget(31);
    /// This player's mana.
    pub const PLAYER_MANA: TriggerTarget = TriggerTarget(32);
    /// This level's elapsed time.
    pub const LEVEL_TIME: TriggerTarget = TriggerTarget(34);
    /// This level's creature count.
    pub const LEVEL_CREATURES: TriggerTarget = TriggerTarget(35);
    /// Action point tagged by a player.
    pub const AP_TAG_PART_OF: TriggerTarget = TriggerTarget(62);
    /// A payday happened.
    pub const LEVEL_PAY_DAY: TriggerTarget = TriggerTarget(46);
    /// This player was killed.
    pub const PLAYER_KILLED: TriggerTarget = TriggerTarget(47);
    /// A wall of this player was breached.
    pub const PLAYER_DUNGEON_BREACHED: TriggerTarget = TriggerTarget(56);
    /// This player breached an enemy wall.
    pub const PLAYER_ENEMY_BREACHED: TriggerTarget = TriggerTarget(57);
    /// A GUI transition ended.
    pub const GUI_TRANSITION_ENDS: TriggerTarget = TriggerTarget(72);

    /// The editor-facing name of this target.
    pub fn name(self) -> &'static str {
        TARGET_NAMES
            .get(self.0 as usize)
            .copied()
            .unwrap_or("Unknown")
    }
}

/// Names of the 76 condition targets, indexed by id.
pub const TARGET_NAMES: [&str; 76] = [
    "None",
    "Flag",
    "Timer",
    "Creature Created",
    "Creature Killed",
    "Creature Slapped",
    "Creature Attacked",
    "Creature Imprisoned",
    "Creature Tortured",
    "Creature Converted",
    "Creature Claimed",
    "Creature Angry",
    "Creature Afraid",
    "Creature Steals",
    "Creature Leaves",
    "Creature Stunned",
    "Creature Dying",
    "Door Destroyed",
    "Object Claimed",
    "Player Creatures",
    "Player Happy Creatures",
    "Player Angry Creatures",
    "Player Creatures Killed",
    "Player Kills Creatures",
    "Player Room Slabs",
    "Player Rooms",
    "Player Room Size",
    "Player Doors",
    "Player Traps",
    "Player Keeper Spell",
    "Player Gold",
    "Player Gold Mined",
    "Player Mana",
    "Player Destroys",
    "Level Time",
    "Level Creatures",
    "Creature Health",
    "Creature Gold Held",
    "Not Used",
    "Action Point Congregate In",
    "Action Point Claim Part Of",
    "Action Point Claim All Of",
    "Action Point Slab Types",
    "Party Created",
    "Party Members Killed",
    "Party Members Captured",
    "Level Pay Day",
    "Player Killed",
    "Portal Gem In Hand",
    "Creature Experience Level",
    "Creature Enters Action Point",
    "Party Enters Action Point",
    "Player Creatures At Level",
    "GUI Button Pressed",
    "Creature Hunger Sated",
    "Creature Picks Up Portal Gem",
    "Player Dungeon Breached",
    "Player Enemy Breached",
    "Player Creature Picked Up",
    "Player Creature Dropped",
    "Player Creature Slapped",
    "Player Creature Sacked",
    "Action Point Tag Part Of",
    "Creature Sacked",
    "Party Members Incapacitated",
    "Creature Picked Up",
    "Player Creature Introduced",
    "Level Played",
    "Player Room Furniture",
    "Action Point Tag All Of",
    "Possessed Creature Enters",
    "Player Slaps",
    "GUI Transition Ends",
    "Player Creatures Grouped",
    "Player Creatures Dying",
    "Player Gems Collected",
];

/// An action type (the `type` byte of an action node).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ActionType(pub u8);

impl ActionType {
    /// Create one creature at a tile.
    pub const CREATE_CREATURE: ActionType = ActionType(1);
    /// Create a portal gem at a tile.
    pub const CREATE_PORTAL_GEM: ActionType = ActionType(2);
    /// Send a creature to an action point.
    pub const SEND_TO_AP: ActionType = ActionType(3);
    /// Show an objective line.
    pub const DISPLAY_OBJECTIVE: ActionType = ActionType(4);
    /// Show an information line.
    pub const INFORMATION: ActionType = ActionType(5);
    /// Make a room, door, trap or spell available.
    pub const MAKE: ActionType = ActionType(6);
    /// Set a level flag.
    pub const FLAG: ActionType = ActionType(7);
    /// Start or reset a timer.
    pub const INITIALIZE_TIMER: ActionType = ActionType(8);
    /// Flash a panel button.
    pub const FLASH_BUTTON: ActionType = ActionType(9);
    /// Win the level.
    pub const WIN_GAME: ActionType = ActionType(10);
    /// Lose the level.
    pub const LOSE_GAME: ActionType = ActionType(11);
    /// Win a sub-objective.
    pub const WIN_SUBOBJECTIVE: ActionType = ActionType(12);
    /// Lose a sub-objective.
    pub const LOSE_SUBOBJECTIVE: ActionType = ActionType(13);
    /// Send a hero party through a gate.
    pub const CREATE_HERO_PARTY: ActionType = ActionType(14);
    /// Set a creature's job.
    pub const SET_OBJECTIVE: ActionType = ActionType(15);
    /// Flash an action point.
    pub const FLASH_ACTION_POINT: ActionType = ActionType(16);
    /// Reveal or conceal an action point.
    pub const REVEAL_ACTION_POINT: ActionType = ActionType(17);
    /// Create or break an alliance.
    pub const SET_ALLIANCE: ActionType = ActionType(18);
    /// Attach a portal gem to a creature.
    pub const ATTACH_PORTAL_GEM: ActionType = ActionType(20);
    /// Force first person.
    pub const FORCE_FIRST_PERSON: ActionType = ActionType(21);
    /// Replace terrain.
    pub const ALTER_TERRAIN_TYPE: ActionType = ActionType(22);
    /// Set a time limit.
    pub const SET_TIME_LIMIT: ActionType = ActionType(23);
    /// Play a speech.
    pub const PLAY_SPEECH: ActionType = ActionType(24);
    /// Show a text string.
    pub const DISPLAY_TEXT_STRING: ActionType = ActionType(25);
    /// Zoom to an action point.
    pub const ZOOM_TO_ACTION_POINT: ActionType = ActionType(26);
    /// Rotate around an action point.
    pub const ROTATE_AROUND_ACTION_POINT: ActionType = ActionType(27);
    /// Generate a creature at an entrance.
    pub const GENERATE_CREATURE: ActionType = ActionType(28);
    /// Make a creature hungry.
    pub const MAKE_HUNGRY: ActionType = ActionType(29);
    /// Show a health flower.
    pub const SHOW_HEALTH_FLOWER: ActionType = ActionType(30);
    /// Follow a camera path.
    pub const FOLLOW_CAMERA_PATH: ActionType = ActionType(31);
    /// Collapse a hero gate.
    pub const COLLAPSE_HERO_GATE: ActionType = ActionType(32);
    /// Change walk/run speed.
    pub const ALTER_SPEED: ActionType = ActionType(33);
    /// Change the music level.
    pub const SET_MUSIC_LEVEL: ActionType = ActionType(34);
    /// Remove a thing from the map.
    pub const REMOVE_FROM_MAP: ActionType = ActionType(35);
    /// Set the fight flag.
    pub const SET_FIGHT_FLAG: ActionType = ActionType(36);
    /// Open or close a portal.
    pub const SET_PORTAL_STATUS: ActionType = ActionType(37);
    /// Widescreen on/off.
    pub const SET_WIDESCREEN_MODE: ActionType = ActionType(38);
    /// Make an object an objective.
    pub const MAKE_OBJECTIVE: ActionType = ActionType(42);
    /// Zoom to a thing.
    pub const ZOOM_TO: ActionType = ActionType(43);
    /// Set creature moods.
    pub const SET_CREATURE_MOODS: ActionType = ActionType(44);
    /// Set system messages.
    pub const SET_SYSTEM_MESSAGES: ActionType = ActionType(45);
    /// Show slab ownership.
    pub const DISPLAY_SLAB_OWNER: ActionType = ActionType(46);
    /// Show the next room type.
    pub const DISPLAY_NEXT_ROOM_TYPE: ActionType = ActionType(47);
    /// Toggle an effect generator.
    pub const TOGGLE_EFFECT_GENERATOR: ActionType = ActionType(48);
    /// Change a room's owner.
    pub const CHANGE_ROOM_OWNER: ActionType = ActionType(49);
    /// Set the slap limit.
    pub const SET_SLAPS_LIMIT: ActionType = ActionType(50);
    /// Set timer speech.
    pub const SET_TIMER_SPEECH: ActionType = ActionType(51);

    /// The editor-facing name of this action.
    pub fn name(self) -> &'static str {
        ACTION_NAMES
            .get(self.0 as usize)
            .copied()
            .unwrap_or("Unknown")
    }
}

/// Names of the action types; unused ids are blank.
pub const ACTION_NAMES: [&str; 52] = [
    "None",
    "Create Creature",
    "Create Portal Gem",
    "Send To Action Point",
    "Display Objective",
    "Information",
    "Make",
    "Flag",
    "Initialize Timer",
    "Flash Button",
    "Win Game",
    "Lose Game",
    "Win Subobjective",
    "Lose Subobjective",
    "Create Hero Party",
    "Set Objective",
    "Flash Action Point",
    "Reveal Action Point",
    "Set Alliance",
    "Unknown 19",
    "Attach Portal Gem",
    "Force First Person",
    "Alter Terrain Type",
    "Set Time Limit",
    "Play Speech",
    "Display Text String",
    "Zoom To Action Point",
    "Rotate Around Action Point",
    "Generate Creature",
    "Make Hungry",
    "Show Health Flower",
    "Follow Camera Path",
    "Collapse Hero Gate",
    "Alter Speed",
    "Set Music Level",
    "Remove From Map",
    "Set Fight Flag",
    "Set Portal Status",
    "Set Widescreen Mode",
    "Unknown 39",
    "Unknown 40",
    "Unknown 41",
    "Make Objective",
    "Zoom To",
    "Set Creature Moods",
    "Set System Messages",
    "Display Slab Owner",
    "Display Next Room Type",
    "Toggle Effect Generator",
    "Change Room Owner",
    "Set Slaps Limit",
    "Set Timer Speech",
];

/// One trigger/action node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TriggerNode {
    /// Node id, used by `next` and `child`.
    pub id: u16,
    /// Sibling id, or 0.
    pub next: u16,
    /// First child id, or 0.
    pub child: u16,
    /// 255 means forever.
    pub repeats: u8,
    /// 213 for a condition, 214 for an action.
    pub tag: u32,
    /// Condition target or action type.
    pub kind: u8,
    /// The eight type-specific parameter bytes.
    pub params: [u8; 8],
}

impl TriggerNode {
    /// Whether this is a condition.
    pub fn is_generic(&self) -> bool {
        self.tag == GENERIC
    }

    /// Whether this is an action.
    pub fn is_action(&self) -> bool {
        self.tag == ACTION
    }

    /// The condition target, if this is a condition.
    pub fn target(&self) -> Option<TriggerTarget> {
        self.is_generic().then_some(TriggerTarget(self.kind))
    }

    /// The action type, if this is an action.
    pub fn action(&self) -> Option<ActionType> {
        self.is_action().then_some(ActionType(self.kind))
    }

    /// Parameter byte `index`.
    pub fn param_u8(&self, index: usize) -> u8 {
        self.params.get(index).copied().unwrap_or(0)
    }

    /// Parameter `u16` at byte `index`.
    pub fn param_u16(&self, index: usize) -> u16 {
        u16::from_le_bytes([self.param_u8(index), self.param_u8(index + 1)])
    }

    /// Parameter `u32` at byte `index`.
    pub fn param_u32(&self, index: usize) -> u32 {
        u32::from_le_bytes([
            self.param_u8(index),
            self.param_u8(index + 1),
            self.param_u8(index + 2),
            self.param_u8(index + 3),
        ])
    }

    /// Comparison operator of a condition: 1 `<`, 2 `<=`, 3 `=`, 4 `>`,
    /// 5 `>=`, 6 `!=`, 0 none.
    pub fn comparison(&self) -> u8 {
        self.param_u8(0)
    }

    /// The right-hand value of most conditions and actions.
    pub fn value(&self) -> u32 {
        self.param_u32(4)
    }

    /// Flag/timer id of a `FLAG`/`TIMER` condition.
    pub fn flag_id(&self) -> u8 {
        self.param_u8(1)
    }

    /// Whether a flag/timer condition compares to its value (1) or another
    /// flag (0).
    pub fn compares_value(&self) -> bool {
        self.param_u8(2) == 1
    }

    /// Player id of a player condition.
    pub fn player_id(&self) -> u8 {
        self.param_u8(3)
    }

    /// Creature id of a `PLAYER_CREATURES` condition.
    pub fn creature_id(&self) -> u8 {
        self.param_u8(1)
    }

    /// Room id of a room condition.
    pub fn room_id(&self) -> u8 {
        self.param_u8(1)
    }

    /// Hero party id of `CREATE_HERO_PARTY`, already one-based.
    pub fn party_id(&self) -> u8 {
        self.param_u8(0).wrapping_add(1)
    }

    /// Spawn style of `CREATE_HERO_PARTY`: 0 none, 1 in place, 2 random.
    pub fn party_kind(&self) -> u8 {
        self.param_u8(1)
    }

    /// Action point of `CREATE_HERO_PARTY`, `DISPLAY_OBJECTIVE`,
    /// `INFORMATION` and several camera actions.
    pub fn action_point(&self) -> u8 {
        self.param_u8(4)
    }

    /// The flag a `FLAG` action writes.
    pub fn action_flag_id(&self) -> u8 {
        self.param_u8(0)
    }

    /// The operator a `FLAG` action uses. Bit 3 assigns, bit 4 adds and
    /// otherwise it subtracts; bit 1 takes the immediate value instead of
    /// the flag `params[4]` names. The campaign stores `0x0A` (assign),
    /// `0x12` (add), `0x0C` (assign another flag) and `0x14` (add another
    /// flag).
    pub fn action_flag_op(&self) -> u8 {
        self.param_u8(1)
    }

    /// The timer a timer action addresses, already one-based.
    pub fn timer_id(&self) -> u8 {
        self.param_u8(0).wrapping_add(1)
    }

    /// Speech/text id of `PLAY_SPEECH` and `DISPLAY_TEXT_STRING`.
    pub fn text_id(&self) -> u32 {
        self.param_u32(0)
    }
}

/// A parsed trigger tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TriggersFile {
    /// Conditions the header declares.
    pub generic_count: u32,
    /// Actions the header declares.
    pub action_count: u32,
    /// Nodes keyed by id; a duplicate id replaces the earlier node, as the
    /// original's map does.
    pub nodes: BTreeMap<u16, TriggerNode>,
}

impl TriggersFile {
    /// Parse a `Triggers.kld`.
    pub fn parse(bytes: &[u8]) -> Result<TriggersFile, TriggersError> {
        if bytes.len() < 0x3C {
            return Err(TriggersError::TooShort);
        }
        let signature = u32_at(bytes, 0);
        if signature != TRIGGERS {
            return Err(TriggersError::WrongSignature {
                expected: TRIGGERS,
                found: signature,
            });
        }
        let declared = u32_at(bytes, 0x08) as usize;
        if declared != bytes.len() {
            return Err(TriggersError::LengthMismatch {
                declared,
                actual: bytes.len(),
            });
        }
        let extra = u32_at(bytes, 0x10) as usize;
        let start = 0x14 + extra + 8;
        if start > bytes.len() {
            return Err(TriggersError::BadContent);
        }
        let generic_count = u32_at(bytes, 0x14);
        let action_count = u32_at(bytes, 0x18);
        let expected = generic_count as usize + action_count as usize;

        let mut nodes = BTreeMap::new();
        let mut offset = start;
        let mut found = 0usize;
        while offset + 8 <= bytes.len() && (expected == 0 || found < expected) {
            let tag = u32_at(bytes, offset);
            let size = u32_at(bytes, offset + 4) as usize;
            if tag != GENERIC && tag != ACTION {
                return Err(TriggersError::BadTag { offset, tag });
            }
            if size < 16 {
                return Err(TriggersError::BadRecord { offset, size });
            }
            let end = offset
                .checked_add(8 + size)
                .filter(|end| *end <= bytes.len())
                .ok_or(TriggersError::BadRecord { offset, size })?;
            let payload = &bytes[offset + 8..end];
            let mut params = [0u8; 8];
            params.copy_from_slice(&payload[..8]);
            let node = TriggerNode {
                params,
                id: u16_at(payload, 8),
                next: u16_at(payload, 10),
                child: u16_at(payload, 12),
                tag,
                kind: payload[size - 2],
                repeats: payload[size - 1],
            };
            nodes.insert(node.id, node);
            offset = end;
            found += 1;
        }
        if expected != 0 && found != expected {
            return Err(TriggersError::RecordCount { expected, found });
        }
        let file = TriggersFile {
            generic_count,
            action_count,
            nodes,
        };
        for node in file.nodes.values() {
            for link in [node.next, node.child] {
                if link != 0 && !file.nodes.contains_key(&link) {
                    return Err(TriggersError::BrokenLink {
                        from: node.id,
                        to: link,
                    });
                }
            }
        }
        Ok(file)
    }

    /// A node by id.
    pub fn get(&self, id: u16) -> Option<&TriggerNode> {
        self.nodes.get(&id)
    }

    /// Ids that no node links to: the top of each script chain.
    pub fn roots(&self) -> Vec<u16> {
        let mut referenced = BTreeSet::new();
        for node in self.nodes.values() {
            if node.next != 0 {
                referenced.insert(node.next);
            }
            if node.child != 0 {
                referenced.insert(node.child);
            }
        }
        self.nodes
            .keys()
            .copied()
            .filter(|id| !referenced.contains(id))
            .collect()
    }

    /// Every `CREATE_HERO_PARTY` action, in id order.
    pub fn hero_parties(&self) -> impl Iterator<Item = &TriggerNode> {
        self.nodes
            .values()
            .filter(|node| node.action() == Some(ActionType::CREATE_HERO_PARTY))
    }

    /// Follow `child` then `next` from `id`, useful for a readable dump.
    pub fn chain(&self, id: u16) -> Vec<&TriggerNode> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        let mut seen = BTreeSet::new();
        while let Some(id) = stack.pop() {
            if id == 0 || !seen.insert(id) {
                continue;
            }
            let Some(node) = self.get(id) else { continue };
            out.push(node);
            if node.next != 0 {
                stack.push(node.next);
            }
            if node.child != 0 {
                stack.push(node.child);
            }
        }
        out
    }
}

/// Why a trigger file could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggersError {
    /// Too short for the container header.
    TooShort,
    /// Another signature.
    WrongSignature {
        /// Expected.
        expected: u32,
        /// Found.
        found: u32,
    },
    /// The length word disagrees with the file.
    LengthMismatch {
        /// Declared.
        declared: usize,
        /// Actual.
        actual: usize,
    },
    /// The content start lies outside the file.
    BadContent,
    /// A record tag other than 213/214.
    BadTag {
        /// Byte offset.
        offset: usize,
        /// Found tag.
        tag: u32,
    },
    /// A record whose size does not fit.
    BadRecord {
        /// Byte offset.
        offset: usize,
        /// Declared payload size.
        size: usize,
    },
    /// The header promised a different number of records.
    RecordCount {
        /// Expected nodes.
        expected: usize,
        /// Found nodes.
        found: usize,
    },
    /// A `next`/`child` id that no node defines.
    BrokenLink {
        /// Source node.
        from: u16,
        /// Missing target.
        to: u16,
    },
}

impl fmt::Display for TriggersError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TriggersError::TooShort => write!(f, "too short for a triggers header"),
            TriggersError::WrongSignature { expected, found } => {
                write!(f, "expected signature {expected}, found {found}")
            }
            TriggersError::LengthMismatch { declared, actual } => {
                write!(f, "file says {declared} bytes but has {actual}")
            }
            TriggersError::BadContent => write!(f, "content starts outside the file"),
            TriggersError::BadTag { offset, tag } => {
                write!(f, "record at {offset:#x} has tag {tag}, not 213/214")
            }
            TriggersError::BadRecord { offset, size } => {
                write!(f, "record at {offset:#x} has bad size {size}")
            }
            TriggersError::RecordCount { expected, found } => {
                write!(f, "header promises {expected} records, found {found}")
            }
            TriggersError::BrokenLink { from, to } => {
                write!(f, "node {from} links to missing node {to}")
            }
        }
    }
}

impl std::error::Error for TriggersError {}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(tag: u32, id: u16, next: u16, child: u16, kind: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&tag.to_le_bytes());
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&[0u8; 8]);
        bytes.extend_from_slice(&id.to_le_bytes());
        bytes.extend_from_slice(&next.to_le_bytes());
        bytes.extend_from_slice(&child.to_le_bytes());
        bytes.push(kind);
        bytes.push(1);
        bytes
    }

    fn build(records: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = vec![0u8; 0x3C];
        bytes[0..4].copy_from_slice(&TRIGGERS.to_le_bytes());
        bytes[4..8].copy_from_slice(&4u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&32u32.to_le_bytes());
        let generics = records
            .iter()
            .filter(|record| u32_at(record, 0) == GENERIC)
            .count() as u32;
        let actions = records.len() as u32 - generics;
        bytes[20..24].copy_from_slice(&generics.to_le_bytes());
        bytes[24..28].copy_from_slice(&actions.to_le_bytes());
        for record in records {
            bytes.extend_from_slice(record);
        }
        let size = bytes.len() as u32;
        bytes[8..12].copy_from_slice(&size.to_le_bytes());
        bytes
    }

    #[test]
    fn reads_a_condition_and_its_action() {
        let bytes = build(&[
            record(GENERIC, 1, 0, 2, TriggerTarget::LEVEL_TIME.0),
            record(ACTION, 2, 0, 0, ActionType::WIN_GAME.0),
        ]);
        let file = TriggersFile::parse(&bytes).unwrap();
        assert_eq!(file.generic_count, 1);
        assert_eq!(file.action_count, 1);
        assert_eq!(file.roots(), vec![1]);
        assert_eq!(
            file.get(1).unwrap().target(),
            Some(TriggerTarget::LEVEL_TIME)
        );
        assert_eq!(file.get(2).unwrap().action(), Some(ActionType::WIN_GAME));
        assert_eq!(file.chain(1).len(), 2);
    }

    #[test]
    fn detects_a_broken_link() {
        let bytes = build(&[record(GENERIC, 1, 0, 99, TriggerTarget::FLAG.0)]);
        assert_eq!(
            TriggersFile::parse(&bytes).unwrap_err(),
            TriggersError::BrokenLink { from: 1, to: 99 }
        );
    }

    #[test]
    fn hero_party_parameters_are_one_based() {
        let mut r = record(GENERIC, 1, 0, 2, TriggerTarget::TIMER.0);
        r[8 + 14] = TriggerTarget::TIMER.0;
        let mut a = record(ACTION, 2, 0, 0, ActionType::CREATE_HERO_PARTY.0);
        // party id 2 (stored 1), in place, at action point 7
        a[8] = 1;
        a[8 + 1] = 0;
        a[8 + 4] = 7;
        let file = TriggersFile::parse(&build(&[r, a])).unwrap();
        let party = file.hero_parties().next().unwrap();
        assert_eq!(party.party_id(), 2);
        assert_eq!(party.action_point(), 7);
    }
}
