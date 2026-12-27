//! Interpreter for the original `Triggers.kld` script tree.
//!
//! The tree is a list of *chains*. A chain starts at a condition no other node
//! links to, and the condition's `next` is the next condition to poll. A
//! condition's `child` starts its own child list: actions run when the
//! condition holds, and nested conditions must hold too before their children
//! run, so a spine of children is one trigger whose conditions are all
//! required. Child lists are walked with the same `next` links. A node with
//! `repeats == 0` never runs. Otherwise the byte is the walk's *mode*: a
//! condition's mode is handed to its children, and an action under mode 1 is
//! cleared after it runs once, while any other mode leaves it running for as
//! long as its condition holds. Conditions stay enabled, so a timer nested
//! under a once-only trigger keeps being polled until it expires (the walk
//! `FUN_0050c000` never reaches its condition decrement at 0x50c081).
//!
//! Condition targets and action ids are the original's byte codes; the names
//! are the editor's own table (see `freedkii-level::triggers`). This module
//! reads the world, so it is deliberately part of the core rather than the
//! level reader: a script reacts to gold, mana, rooms, time and creatures.
//!
//! The conditions the retail levels actually use are implemented: flags,
//! timers, level time, gold, mana, room counts, creature counts, paydays,
//! defeat, the GUI-transition marker and
//! the bare creature event hooks (a creature created, hit, dying, slapped or
//! tortured, and a creature picked up or put down by the hand). Party
//! conditions count the members each spawned party brought in and what became
//! of them. Keeper-spell and GUI-button conditions use the same 1-based
//! `KeeperSpells.kwd`, `Rooms.kwd`, `Creatures.kwd`, `Doors.kwd` and
//! `Traps.kwd` records the editor writes. Conversions, theft and fear are
//! raised on the thing's own tree as they happen, and a dig through a wall that
//! borders another player's ground counts for condition 57. Actions that change
//! visible state — flags, timers, objective and information text, speeches,
//! hero parties, creature objectives, portal state, terrain, room
//! availability, win/lose — are performed, as are the camera requests, 30's
//! health flower and 38 `Set Widescreen Mode`; the actions whose things the
//! port has no entity for are recorded and ignored.
//!
//! Action points have a second, private walk of their own: the original runs
//! each point's trigger chain every tick with the point as the subject, and
//! its conditions 39..42, 62, 69 and 70 count the point's own tiles. Those
//! kinds are false in the level's walk, exactly as the original's level
//! evaluators (which have no case for them) behave.
//!
//! Placed things have one too. A keeper creature's, a good creature's and a
//! party member's `Things.kld` record all carry a condition id at +24; the
//! original stores it as the behaviour's `TriggerRoot` (`+0x418`) and its
//! tick calls `FUN_00491b30` with it, so the top action layer runs with that
//! creature as the subject. Those chains are cut out of the level's roots,
//! like action points, and walked once per creature or hero. Actions that need
//! a subject act on it: 29 `Make Hungry` feeds a creature, 35
//! `Remove From Map` takes the creature or hero whose tree fired out of the
//! realm, 20 `Attach Portal Gem` hands that thing the realm's Gem, 21 `Force
//! First Person` possesses a creature, 42 `Make Objective` marks it in one of
//! the level's six objective slots, and 43 `Zoom To` looks at it. An action
//! point is a thing as well, so its own chain marks the point; the player
//! walk's Make Objective marks the player's dungeon heart. The top
//! condition layer reads the thing only for 36 `Creature
//! Health`, 37 `Creature Gold Held` and 49 `Creature Experience Level`;
//! every other kind is handed the thing's owner player (`thing+0x2a`), so
//! only those three are answered from the subject and the player-facing
//! counts walk that player's own creatures.

use std::collections::BTreeMap;

use crate::{
    Creature, CreatureKind, DoorKind, Hero, HeroKind, Outcome, RoomKind, Spell, Tile, TrapKind,
    World, CAMPAIGN_LEVELS, MAX_LEVEL, TICKS_PER_SECOND,
};

/// Node tag of a condition.
pub const CONDITION: u32 = 213;
/// Node tag of an action.
pub const ACTION: u32 = 214;

/// Level flags: the `0x80` bytes at `Level+0x2ff0`. Id `0x80` is not one
/// of them, it is the level score (`Level+0x6322`).
pub const FLAGS: usize = 128;
/// Level timers: the `0x10` words at `Level+0xc1c` (byte `0x3070`).
/// A timer is a stopwatch, not a countdown: the slot holds the level time
/// the timer started at.
pub const TIMERS: usize = 16;

/// One condition or action record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptNode {
    /// Node id.
    pub id: u16,
    /// Next node in the chain.
    pub next: u16,
    /// First child action.
    pub child: u16,
    /// 255 is forever.
    pub repeats: u8,
    /// [`CONDITION`] or [`ACTION`].
    pub tag: u32,
    /// Condition target or action type.
    pub kind: u8,
    /// The eight authored parameter bytes.
    pub params: [u8; 8],
}

impl ScriptNode {
    /// Whether this node is a condition.
    pub fn is_condition(&self) -> bool {
        self.tag == CONDITION
    }

    /// Whether this node is an action.
    pub fn is_action(&self) -> bool {
        self.tag == ACTION
    }

    /// Parameter byte.
    pub fn param_u8(&self, index: usize) -> u8 {
        self.params.get(index).copied().unwrap_or(0)
    }

    /// Little-endian `u16` parameter.
    pub fn param_u16(&self, index: usize) -> u16 {
        u16::from_le_bytes([self.param_u8(index), self.param_u8(index + 1)])
    }

    /// Little-endian `u32` parameter.
    pub fn param_u32(&self, index: usize) -> u32 {
        u32::from_le_bytes([
            self.param_u8(index),
            self.param_u8(index + 1),
            self.param_u8(index + 2),
            self.param_u8(index + 3),
        ])
    }

    /// Comparison operator: 1 `<`, 2 `<=`, 3 `=`, 4 `>`, 5 `>=`, 6 `!=`.
    pub fn comparison(&self) -> u8 {
        self.param_u8(0)
    }

    /// The right-hand value of most conditions and actions.
    pub fn value(&self) -> u32 {
        self.param_u32(4)
    }
}

/// The thing whose own trigger tree fired an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Subject {
    /// A Keeper or wild creature, by its [`crate::Creature::id`].
    Creature(u32),
    /// A hero, by its [`crate::Hero::id`].
    Hero(u32),
    /// An action point, by the authored `Things.kld` id its chain runs for.
    ///
    /// An action point is a thing, so its own chain's `Make Objective` marks
    /// the point itself. The retail slot stores the point thing's runtime id;
    /// the port keys the mark by the authored id its walk already carries.
    ActionPoint(u8),
    /// A player, by `Players.kld` id.
    ///
    /// The player walk `FUN_004be6b0` stores the word at the player's own
    /// `+4`, its id, with type zero, ignoring the record: the objective is
    /// that player's dungeon heart.
    Player(u8),
}

/// A hero party member stored in `Things.kld` and spawned by a trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptHero {
    /// Hero type.
    pub kind: HeroKind,
    /// Authored experience level.
    pub level: u32,
    /// Hit points as a percentage of the maximum.
    pub health_percent: u32,
    /// Authored tile.
    pub at: (i32, i32),
    /// Whether this member is a named lord.
    pub boss: bool,
    /// Gold the author gave it, the record's gold field. It joins the kind's
    /// bounty, so the purse is collected when the member falls.
    pub gold: u32,
    /// Condition node the member's own trigger tree starts at, the record's
    /// word at +24. Zero means the member runs no tree.
    pub trigger: u16,
    /// Exact `Creatures.kwd` id from the record, preserved even when a named
    /// lord folds to a common [`HeroKind`]. Condition 39 compares this byte.
    pub species: u8,
}

/// The authored script plus the level data its actions address.
#[derive(Clone, Debug, Default)]
pub struct Script {
    /// Every node by id.
    pub nodes: BTreeMap<u16, ScriptNode>,
    /// Chain heads.
    pub roots: Vec<u16>,
    /// The level's entry chain, `Level+0x12b4`, from the `levelN.kwd` record
    /// 223 word at `+0x1180`. Zero runs none.
    ///
    /// The original's level tick calls `FUN_0050c000(id, repeats)` with this
    /// word and nothing else; the other unreferenced nodes in a map are
    /// editor leftovers or are started by trigger-group actions.
    pub entry: u16,
    /// Per-player trigger chains, from each `Players.kld` record's word 39
    /// bytes before its end. The original keeps 24 slots at `Level+0x30b0`
    /// and runs every nonzero chain with mode 1, beside the level entry. The
    /// pair is the player's `Players.kld` id and its chain, because the
    /// slot's own player is the subject the chain's conditions ask about
    /// (trigger kind 47 is "this player was killed").
    pub player_triggers: Vec<(u8, u16)>,
    /// Action points by authored id, as inclusive tile boxes.
    pub action_points: BTreeMap<u8, ((i32, i32), (i32, i32))>,
    /// Trigger chain each action point runs every tick, by authored id.
    ///
    /// The original gives an action point its own walk over this chain with
    /// the point itself as the subject, so its conditions ask about the
    /// point's own tiles. `Level+0x12b4` names the level's chain, not these.
    pub action_point_triggers: BTreeMap<u8, u16>,
    /// Nodes reachable from an action point's trigger chain.
    ///
    /// They belong to the point's walk, so the level's walk skips them (the
    /// original starts the two at different entries).
    pub action_point_nodes: std::collections::BTreeSet<u16>,
    /// Roots of the trees placed things carry, the thing record's word at
    /// +24: keeper creatures, good creatures and party members. Each chain
    /// runs every tick with its own creature or hero as the subject.
    pub thing_triggers: std::collections::BTreeSet<u16>,
    /// Nodes reachable from a placed thing's own tree, kept out of the level
    /// walk for the same reason an action point's nodes are.
    pub thing_nodes: std::collections::BTreeSet<u16>,
    /// `Players.kld` id of the human Keeper, the owner the action point
    /// conditions test.
    pub human_player: u8,
    /// Hero parties by authored id.
    pub parties: BTreeMap<u8, Vec<ScriptHero>>,
    /// `Things.kld` creature id to core kind.
    pub creature_kinds: Vec<Option<CreatureKind>>,
    /// Level text, indexed by trigger id.
    pub texts: Vec<String>,
    /// Narrator lines shared across levels, indexed by speech id.
    pub speeches: Vec<String>,
    /// The level's own speech bank, when the install ships one.
    pub speech_bank: Option<std::path::PathBuf>,
}

impl Script {
    /// An empty script.
    pub fn new() -> Script {
        Script {
            creature_kinds: vec![None; 256],
            ..Script::default()
        }
    }

    /// Add a node. A later duplicate id replaces the earlier record, as the
    /// original's id map does.
    pub fn add(&mut self, node: ScriptNode) {
        self.nodes.insert(node.id, node);
    }

    /// Work out the chain heads: nodes no other node links to.
    ///
    /// Action point chains are cut out of the level's list: the original runs
    /// them from the point's own walk, and running them twice would fire
    /// their actions twice.
    pub fn finish(&mut self) {
        self.action_point_nodes.clear();
        for trigger in self.action_point_triggers.values().copied() {
            let mut stack = vec![trigger];
            while let Some(id) = stack.pop() {
                if id == 0 || !self.action_point_nodes.insert(id) {
                    continue;
                }
                if let Some(node) = self.nodes.get(&id) {
                    stack.push(node.next);
                    stack.push(node.child);
                }
            }
        }
        self.thing_nodes.clear();
        for trigger in self.thing_triggers.iter().copied() {
            let mut stack = vec![trigger];
            while let Some(id) = stack.pop() {
                if id == 0 || !self.thing_nodes.insert(id) {
                    continue;
                }
                if let Some(node) = self.nodes.get(&id) {
                    stack.push(node.next);
                    stack.push(node.child);
                }
            }
        }
        let mut referenced = std::collections::BTreeSet::new();
        for node in self.nodes.values() {
            if node.next != 0 {
                referenced.insert(node.next);
            }
            if node.child != 0 {
                referenced.insert(node.child);
            }
        }
        self.roots = self
            .nodes
            .keys()
            .copied()
            .filter(|id| !referenced.contains(id))
            .filter(|id| !self.action_point_nodes.contains(id))
            .filter(|id| !self.thing_nodes.contains(id))
            .collect();
    }

    /// A node by id.
    pub fn get(&self, id: u16) -> Option<&ScriptNode> {
        self.nodes.get(&id)
    }

    /// Text by trigger id.
    pub fn text(&self, id: u32) -> Option<&str> {
        self.texts
            .get(id as usize)
            .map(String::as_str)
            .filter(|text| !text.is_empty())
    }

    /// Speech subtitle by id.
    pub fn speech(&self, id: u32) -> Option<&str> {
        self.speeches
            .get(id as usize)
            .map(String::as_str)
            .filter(|text| !text.is_empty())
    }

    /// The subtitle a trigger speech id names.
    ///
    /// Campaign speech ids below the level's own line count address its
    /// `LEVELn.str` table, whose recordings sit one-for-one in the level's
    /// speech bank. Larger ids are narrator lines from `Speech.str`.
    pub fn speech_line(&self, id: u32) -> Option<&str> {
        self.text(id).or_else(|| self.speech(id))
    }

    /// A party, accepting the authored id or its zero-based neighbour.
    pub fn party(&self, id: u8) -> Option<&Vec<ScriptHero>> {
        self.parties
            .get(&id)
            .or_else(|| id.checked_sub(1).and_then(|id| self.parties.get(&id)))
    }

    /// An action point, accepting the authored id or its zero-based neighbour.
    pub fn action_point(&self, id: u8) -> Option<((i32, i32), (i32, i32))> {
        self.action_points
            .get(&id)
            .or_else(|| id.checked_sub(1).and_then(|id| self.action_points.get(&id)))
            .copied()
    }

    /// The centre of an action point, or the dungeon heart when it is unknown.
    pub fn action_point_centre(&self, id: u8, heart: (i32, i32)) -> (i32, i32) {
        self.action_point(id)
            .map(|(start, end)| ((start.0 + end.0) / 2, (start.1 + end.1) / 2))
            .unwrap_or(heart)
    }

    /// The core creature kind a `Things.kld` creature id names.
    pub fn creature_kind(&self, id: u8) -> Option<CreatureKind> {
        self.creature_kinds.get(id as usize).copied().flatten()
    }
}

/// One `0x4ba8e0(manager, event, owner, arg1, arg2, flag)` call.
///
/// The original hands manager/audio events to the level's manager; the
/// headless core queues them for a front end to take and clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ManagerEvent {
    /// Manager event id.
    pub event: u16,
    /// Owning player/side id.
    pub owner: u8,
    /// First manager argument.
    pub arg1: u32,
    /// Second manager argument.
    pub arg2: u32,
    /// Final flag word.
    pub flag: u32,
}

/// One manager sound cue queued for the audio front end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundEffect {
    /// Owning player/side id.
    pub owner: u8,
    /// Manager sound cue id.
    pub cue: u16,
    /// Tile where the cue was raised.
    pub at: (i32, i32),
}

/// Mutable script state, saved with the game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptState {
    /// Level flags.
    pub flags: [u32; FLAGS],
    /// The level time each timer started at; a zero slot is not running.
    pub timers: [u32; TIMERS],
    /// How often each node has fired.
    pub fired: BTreeMap<u16, u32>,
    /// Keeper creatures hit by an enemy since the level began.
    pub creatures_attacked: u32,
    /// Keeper creatures that have died since the level began.
    pub creatures_killed: u32,
    /// Keeper creatures created since the level began.
    pub creatures_created: u32,
    /// Keeper creatures that have reached zero health since the level began.
    ///
    /// Kept for saves and the death log; kind 16 is raised on the dying
    /// thing's own tree instead of being read from this count.
    pub creatures_dying: u32,
    /// Prisoners broken in a torture chamber since the level began.
    pub creatures_tortured: u32,
    /// Creatures and intruders that entered a dread panic episode since the
    /// level began. Kind 12 is raised unconditionally on the thing's own tree
    /// at the dread sample (`0x48209C`); this count is only a save/GUI
    /// transition summary and is not read by any condition.
    pub creatures_afraid: u32,
    /// Walls the Keeper's imps dug through that bordered another player's
    /// ground since the level began.
    ///
    /// Condition 57 is "this player breached an enemy wall". The original's
    /// event source is not recovered; the port counts a dig of a rock, gold or
    /// gem tile that touches ground another player owns, which is what
    /// breaking into an enemy dungeon means in the grid this port keeps.
    pub walls_breached: u32,
    /// Creatures slapped by the player.
    pub slaps: u32,
    /// Creatures picked up with the hand.
    pub creatures_picked_up: u32,
    /// Creatures put back down with the hand.
    pub creatures_dropped: u32,
    /// Keeper spells cast, keyed by their 1-based `KeeperSpells.kwd` record.
    pub keeper_spells_cast: BTreeMap<u8, u32>,
    /// GUI palette buttons pressed, keyed by object kind and 1-based record:
    /// 1 room, 2 creature, 3 door, 4 trap, 5 spell.
    pub gui_buttons: BTreeMap<(u8, u8), u32>,
    /// Hero ids each spawned party brought into the realm.
    pub party_members: BTreeMap<u8, Vec<u32>>,
    /// Party members killed, by authored party id.
    pub party_kills: BTreeMap<u8, u32>,
    /// Party members captured, by authored party id.
    pub party_captures: BTreeMap<u8, u32>,
    /// Party members a `Turncoat` spell converted, by authored party id.
    ///
    /// The original's converted creature keeps the party byte it was born
    /// with, so it is still in the level's thing list and conditions 44 and
    /// 64 do not count it as missing. The core removes the hero from its own
    /// list when it joins the dungeon, so the roster subtraction remembers
    /// the ids here.
    pub party_turncoats: BTreeMap<u8, Vec<u32>>,
    /// Objective lines, oldest first.
    pub objective: Vec<String>,
    /// Information lines shown to the player.
    pub information: Vec<String>,
    /// Speech ids waiting for a front end to play.
    pub speeches: Vec<u32>,
    /// Player message ids queued by portal departures `(owner, id)`.
    /// Transient and not saved; a front end takes and clears them.
    pub player_messages: Vec<(u8, u16)>,
    /// Player record/effect ids queued by portal departures `(owner, id)`.
    /// Transient and not saved; a front end takes and clears them.
    pub player_records: Vec<(u8, u16)>,
    /// Manager sound ids queued by portal departures `(owner, id)`.
    /// Transient and not saved; a front end takes and clears them.
    pub portal_sounds: Vec<(u8, u16)>,
    /// Manager event calls queued by `0x4ba8e0` stand-ins.
    /// Transient and not saved; a front end takes and clears them.
    pub manager_events: Vec<ManagerEvent>,
    /// Manager sound cues queued by handlers and effects.
    /// Transient and not saved; a front end takes and clears them.
    pub sound_effects: Vec<SoundEffect>,
    /// Action points revealed so far.
    pub revealed: Vec<u8>,
    /// Where the script last asked the viewport to look, in tiles. A front
    /// end takes it once and clears it.
    pub camera_target: Option<(i32, i32)>,
    /// How a scripted rotation asked the viewport to turn around the action
    /// point: `(degrees, milliseconds)`. Action 27 stores the angle as a
    /// `u16` at `params[2..3]` in units where `0x168` (360) is a full turn,
    /// and the duration as a `u32` at `params[4..7]` in seconds (the original
    /// multiplies it by 1000). A front end takes it once and clears it; the
    /// native GUI has no free camera angle, so it centres on the point and
    /// leaves the turn unrendered.
    pub camera_rotation: Option<(i32, u32)>,
    /// The camera path a script asked the viewport to follow, as `(path id,
    /// action point, once)`. Action 31 stores the path id in `params[0]`, the
    /// action point in `params[1]` and sets bit 31 of the original's message
    /// when `params[2]` is nonzero (the "play once" flag). Every shipped
    /// record groups its path and action point this way, and the action
    /// point always resolves. A front end takes it once and clears it.
    pub camera_path: Option<(u8, u8, bool)>,
    /// The simulation speed a script asked for: 0 normal, 1 fast. A front end
    /// takes it once and clears it. Action 33 asks for 0 when its parameter is
    /// zero and 1 for anything else (`FUN_00491e30` case 0x21 hands
    /// `params[0] != 0` to `FUN_00480ce0`), so the action never picks a third
    /// rate even though the level's definition carries one.
    pub speed: Option<u8>,
    /// Palette buttons the script flashed, as `(object kind, 1-based record)`.
    pub flashed_buttons: Vec<(u8, u8)>,
    /// Parties already spawned.
    pub parties_spawned: Vec<u8>,
    /// Whether the front end finished the level's opening transition. The
    /// original's condition 72 polls the front end's screen object; with no
    /// front end a level is already past the transition, so the core starts
    /// true and the GUI clears it while its briefing screen is up.
    pub transition_ended: bool,
    /// Bit `0x400` of the player word at `+0x76`: whether the player's portal
    /// draws creatures. Action 37 (`Set Portal Status`) sets or clears it, and
    /// `FUN_004d1de0` — the routine that creates the arriving creature —
    /// returns zero immediately unless the bit is set (`0x4d1deb-0x4d1e00`).
    /// `FUN_004d1d30` (action 28) forces the bit on for its own spawn and
    /// restores the previous state, so a scripted creature still arrives
    /// through a closed portal.
    ///
    /// The port starts it open. Only nine of the shipped maps ever issue
    /// action 37 — levels 1-4, 7-9, 11A and 11B — and every one of them sets
    /// the flag to one before it ever clears it; the player reset at
    /// `0x4af170` clears a dozen other `+0x76` bits but leaves this one alone.
    pub portal_status: bool,
    /// Seconds left when the script set a time limit.
    pub time_limit: Option<u32>,
    /// The script's three per-level toggles, the byte the original keeps at
    /// `Level + 0x6321`: bit 0 the creature moods, bit 1 the system messages
    /// and bit 2 the timer speech. The level constructor sets all three
    /// (`or cl,7` then the store, 0x4fe7cf), and each action sets its bit from
    /// the action's first parameter being exactly one.
    pub toggles: u8,
    /// Ticks left on the scripted health-flower display (action 30).
    ///
    /// The original stores one player-level expiry, `player+0x4aa = now +
    /// params[0]*DAT_006dd618` (`FUN_00491e30` case 0x1e), so the action
    /// needs no subject and covers every creature the player owns. The
    /// shipped tutorial asks for 60 seconds while the voice explains the
    /// petals, and the mystery level asks for the same.
    pub health_flower: u32,
    /// Player alliances the script set (action 18), as ordered player-id
    /// pairs. Mode 0 allies the pair and any other mode clears it, matching
    /// the handler at `0x50c980` case 0x12, which writes the same byte into
    /// both players' records.
    pub alliances: Vec<(u8, u8)>,
    /// Whether the script turned the cinematic widescreen view on (action 38).
    ///
    /// The middle action layer handles the kind at `FUN_004be6b0` case 0x26
    /// (`0x4be9fd`): after the current-player check it posts the front end
    /// message 0x74 carrying a one, a zero, a zero and the player id, then
    /// calls the screen object's vtable slot 0x38 when `params[0]` is one and
    /// slot 0x34 otherwise. The level intro at `0x4b5fbc` sends the same
    /// message and calls slot 0x38 when it starts its fly-in, so the pair
    /// switches that view on and off. All 34 records in the campaign store 0
    /// or 1 in the first parameter. What the screen object does with the flag lives
    /// in the renderer, which the port does not have; the GUI hides its
    /// interface and widens the view to the whole window for it.
    pub widescreen: bool,
    /// The most slaps the script allows this realm (action 50).
    ///
    /// `FUN_004be6b0` case 0x32 (`0x4beace`) pushes `[record+4]` — the dword
    /// in `params[1..5]` — through the level's vtable slot `+0x36c`; the
    /// setter `0x4fe2d0` stores it at `Level+0x6338` and the getter
    /// `0x4fe2c0` reads it back. The field is set to `0xffffffff` when the
    /// level is reset (`0x4fed58`), which is no limit, and no campaign record
    /// uses the action. The HUD reads the getter at `0x425a64` and `0x426142`
    /// and shows `max - Level+0xec2`, the level's slap count.
    pub slap_limit: u32,
    /// Things the script marked as objectives (action 42), in slot order.
    ///
    /// `FUN_00491e30` case 0x2a (`0x4921a7`) keeps six slots in the level. A
    /// trigger with a thing as its subject finds the first free slot and
    /// stores the thing's id and `params[0]`; a record whose first parameter
    /// is zero finds the slot holding its own thing's id and clears it. An
    /// action point is a thing, so its own chain marks the point. The player
    /// walk (`FUN_004be6b0` case 0x2a) fills the first free slot with the
    /// player's own id word at `+4` and type zero, ignoring the record: the
    /// human Keeper's dungeon heart. The GUI draws a marker over the marked
    /// thing, point or heart.
    pub objective_marks: Vec<(Subject, u8)>,
    /// Actions the interpreter saw but does not model.
    pub ignored: Vec<u8>,
}

impl Default for ScriptState {
    fn default() -> ScriptState {
        ScriptState {
            flags: [0; FLAGS],
            timers: [0; TIMERS],
            fired: BTreeMap::new(),
            creatures_attacked: 0,
            creatures_killed: 0,
            creatures_created: 0,
            creatures_dying: 0,
            creatures_tortured: 0,
            creatures_afraid: 0,
            walls_breached: 0,
            slaps: 0,
            creatures_picked_up: 0,
            creatures_dropped: 0,
            keeper_spells_cast: BTreeMap::new(),
            gui_buttons: BTreeMap::new(),
            party_members: BTreeMap::new(),
            party_kills: BTreeMap::new(),
            party_captures: BTreeMap::new(),
            party_turncoats: BTreeMap::new(),
            objective: Vec::new(),
            information: Vec::new(),
            speeches: Vec::new(),
            player_messages: Vec::new(),
            player_records: Vec::new(),
            portal_sounds: Vec::new(),
            manager_events: Vec::new(),
            sound_effects: Vec::new(),
            revealed: Vec::new(),
            camera_target: None,
            camera_rotation: None,
            camera_path: None,
            speed: None,
            flashed_buttons: Vec::new(),
            parties_spawned: Vec::new(),
            transition_ended: true,
            portal_status: true,
            time_limit: None,
            toggles: 0b111,
            health_flower: 0,
            alliances: Vec::new(),
            widescreen: false,
            slap_limit: u32::MAX,
            objective_marks: Vec::new(),
            ignored: Vec::new(),
        }
    }
}

impl ScriptState {
    /// A flag's value.
    pub fn flag(&self, id: u8) -> u32 {
        self.flags.get(id as usize).copied().unwrap_or(0)
    }

    /// The level time a timer started at, or 0 when it is not running.
    pub fn timer(&self, id: u8) -> u32 {
        self.timers.get(id as usize).copied().unwrap_or(0)
    }

    /// The newest objective line.
    pub fn objective_line(&self) -> Option<&str> {
        self.objective.last().map(String::as_str)
    }

    /// Whether two players are allied. The stored pairs are symmetric and
    /// ordered smallest-first.
    pub fn allied(&self, a: u8, b: u8) -> bool {
        if a == b {
            return true;
        }
        self.alliances.contains(&(a.min(b), a.max(b)))
    }

    /// Whether the script wants system messages shown.
    pub fn messages_enabled(&self) -> bool {
        self.toggles & 0b10 != 0
    }

    /// Whether the script wants creatures to show their moods.
    pub fn creature_moods(&self) -> bool {
        self.toggles & 0b01 != 0
    }

    /// Whether the countdown timer speaks as it runs.
    pub fn timer_speech(&self) -> bool {
        self.toggles & 0b100 != 0
    }

    /// Members of one authored party killed; ids are the authored ones, so
    /// zero is an ordinary party id.
    pub fn party_kills(&self, party: u8) -> u32 {
        count_party(&self.party_kills, party)
    }

    /// Members of one authored party captured; ids are the authored ones, so
    /// zero is an ordinary party id.
    pub fn party_captures(&self, party: u8) -> u32 {
        count_party(&self.party_captures, party)
    }

    /// Members of one party the simulation watched leave play, killed or
    /// captured. Falls back to this when a level authors no roster.
    pub fn party_casualties(&self, party: u8) -> u32 {
        self.party_kills(party) + self.party_captures(party)
    }

    /// How often a 1-based `KeeperSpells.kwd` record has been cast.
    pub fn keeper_spell_casts(&self, record: u8) -> u32 {
        self.keeper_spells_cast.get(&record).copied().unwrap_or(0)
    }

    /// How often a GUI button has been pressed. `kind` is 1 room, 2 creature,
    /// 3 door, 4 trap or 5 spell; `id` is the 1-based record in that table.
    pub fn gui_button_presses(&self, kind: u8, id: u8) -> u32 {
        self.gui_buttons.get(&(kind, id)).copied().unwrap_or(0)
    }
}

fn count_party(counts: &BTreeMap<u8, u32>, party: u8) -> u32 {
    // Party ids are the authored ones, zero included: realm 17 asks for party
    // 0's kills and authors a roster for it, so zero is not "every party".
    counts.get(&party).copied().unwrap_or(0)
}

fn compare(left: u32, op: u8, right: u32) -> bool {
    match op {
        1 => left < right,
        2 => left <= right,
        3 => left == right,
        4 => left > right,
        5 => left >= right,
        6 => left != right,
        _ => false,
    }
}

impl World {
    /// Adopt a level's authored script and start every flag and timer at zero.
    pub fn install_script(&mut self, script: Script) {
        let nodes = script.nodes.len();
        let chains = script.roots.len();
        self.script = Some(script);
        self.script_state = ScriptState::default();
        self.log(format!(
            "Level script loaded: {nodes} nodes across {chains} chains."
        ));
        // A placed thing raises "Creature Created" when the map puts it down:
        // the tile-placement path does it at `0x500a0c`, after the record's +24
        // word has become the thing's trigger root. The authored creature and
        // party trees are in the world by now, so raise it once for each.
        let placed: Vec<Subject> = self
            .creatures
            .iter()
            .filter(|creature| creature.trigger != 0)
            .map(|creature| Subject::Creature(creature.id))
            .chain(self.hero_trees.keys().copied().map(Subject::Hero))
            .collect();
        for subject in placed {
            self.script_raise(subject, 3);
        }
    }

    /// Attach the level's script to a restored world, keeping the flags,
    /// timers and fire counts that the save restored.
    pub fn reattach_script(&mut self, script: Script) {
        self.script = Some(script);
    }

    /// Whether a script is installed.
    pub fn has_script(&self) -> bool {
        self.script.is_some()
    }

    /// The current authored objective, when the script has shown one.
    pub fn script_objective(&self) -> Option<&str> {
        self.script_state.objective_line()
    }

    /// Whether the script's health-flower display is still running (action
    /// 30). While it is, the GUI draws the flower over every creature the
    /// Keeper owns.
    pub fn health_flowers_visible(&self) -> bool {
        self.script_state.health_flower > 0
    }

    /// Whether the script switched the cinematic widescreen view on (action
    /// 38). While it is on the GUI hides its interface and shows the realm
    /// over the whole window.
    pub fn widescreen(&self) -> bool {
        self.script_state.widescreen
    }

    /// The slaps the script allows this realm (action 50), `u32::MAX` when it
    /// set none.
    pub fn slap_limit(&self) -> u32 {
        self.script_state.slap_limit
    }

    /// Slaps left under the script's limit, when one was set. The count is
    /// `ScriptState::slaps`, the same slap events the script's conditions
    /// read.
    pub fn slaps_left(&self) -> Option<u32> {
        (self.script_state.slap_limit != u32::MAX)
            .then(|| self.script_state.slap_limit.saturating_sub(self.script_state.slaps))
    }

    /// The things the script marked as objectives (action 42), in slot order.
    pub fn objective_marks(&self) -> &[(Subject, u8)] {
        &self.script_state.objective_marks
    }

    /// The marker type of one marked thing, when a trigger marked it.
    pub fn objective_kind(&self, subject: Subject) -> Option<u8> {
        self.script_state
            .objective_marks
            .iter()
            .find(|(marked, _)| *marked == subject)
            .map(|(_, kind)| *kind)
    }

    /// The tiles of an authored action point, when the level carries one.
    pub fn script_action_point(&self, id: u8) -> Option<((i32, i32), (i32, i32))> {
        self.script
            .as_ref()
            .and_then(|script| script.action_point(id))
    }

    /// The level time in whole seconds, the clock the trigger timers keep.
    fn level_seconds(&self) -> u32 {
        (self.tick / TICKS_PER_SECOND as u64) as u32
    }

    /// Run one tick of the script tree.
    pub(crate) fn run_script(&mut self) {
        if self.script.is_none() {
            return;
        }
        if self.tick % TICKS_PER_SECOND as u64 == 0 {
            if let Some(limit) = self.script_state.time_limit {
                let left = limit.saturating_sub(1);
                self.script_state.time_limit = Some(left);
                if left == 0 {
                    self.script_state.time_limit = None;
                    if self.outcome.is_none() {
                        self.outcome = Some(Outcome::Defeat);
                        self.log("Time is up. The realm is lost.");
                    }
                }
            }
        }

        let mut actions: Vec<(ScriptNode, Option<Subject>, Option<u8>)> = Vec::new();
        let mut fired: Vec<u16> = Vec::new();
        if let Some(script) = &self.script {
            // The original's level tick starts exactly two kinds of chain:
            // the level entry word (`Level+0x12b4`, `FUN_005123a0`) and the
            // per-player slots at `Level+0x30b0`. A map's other unreferenced
            // nodes are editor leftovers or are started by a trigger-group
            // action the port does not model, so they are not walked.
            let mut chains: Vec<(u16, u8, Option<Subject>)> = Vec::new();
            if script.entry != 0 {
                let mode = script
                    .get(script.entry)
                    .map(|node| node.repeats)
                    .unwrap_or(1);
                chains.push((script.entry, mode, None));
            }
            for (id, trigger) in &script.player_triggers {
                // `FUN_0050c000` is called with mode 1 for a player chain, and
                // the chain's own player is its subject: the evaluator is
                // handed that player's thing (`FUN_004bdbb0` reads `+0x132`
                // on it), so trigger kind 47 asks about this player.
                chains.push((*trigger, 1, Some(Subject::Player(*id))));
            }
            // A hand-built script that names neither word has no authored
            // entry to honour; walking its graph heads keeps callers that
            // only know the nodes working.
            if chains.is_empty() {
                for root in &script.roots {
                    let mode = script.get(*root).map(|node| node.repeats).unwrap_or(1);
                    chains.push((*root, mode, None));
                }
            }
            for (root, mode, subject) in chains {
                // The walker's mode starts as the root's repeats byte and is
                // handed down to its children (`DKII.exe` 0x50c06b), as
                // `walk_chain` explains. A player chain walks with that
                // player as its subject, so kind 47 can answer for it.
                self.walk_chain(root, mode, None, None, subject, &mut actions, &mut fired);
            }
            // Each action point runs its own chain with itself as the
            // subject: the point's tiles are what its conditions count, and
            // its id names the thing an action there marks.
            let points: Vec<(u8, u16, ((i32, i32), (i32, i32)))> = script
                .action_point_triggers
                .iter()
                .filter_map(|(id, trigger)| {
                    script
                        .action_points
                        .get(id)
                        .map(|rect| (*id, *trigger, *rect))
                })
                .collect();
            for (id, trigger, rect) in points {
                let mode = script
                    .get(trigger)
                    .map(|node| node.repeats)
                    .unwrap_or(1);
                self.walk_chain(
                    trigger,
                    mode,
                    Some(rect),
                    Some(id),
                    None,
                    &mut actions,
                    &mut fired,
                );
            }
            // Every creature with a tree of its own walks it with itself as
            // the subject, the way the original's creature update does.
            let own: Vec<(u32, u16)> = self
                .creatures
                .iter()
                .filter(|creature| creature.trigger != 0)
                .map(|creature| (creature.id, creature.trigger))
                .collect();
            for (id, trigger) in own {
                let mode = self
                    .script
                    .as_ref()
                    .and_then(|script| script.get(trigger))
                    .map(|node| node.repeats)
                    .unwrap_or(1);
                self.walk_chain(
                    trigger,
                    mode,
                    None,
                    None,
                    Some(Subject::Creature(id)),
                    &mut actions,
                    &mut fired,
                );
            }
            // Heroes carry one as well: a placed good creature and every
            // party member store the same +24 word, and the original's hero
            // update runs the chain from the hero itself.
            let heroes: Vec<(u32, u16)> = self
                .heroes
                .iter()
                .filter_map(|hero| {
                    self.hero_trees
                        .get(&hero.id)
                        .copied()
                        .filter(|trigger| *trigger != 0)
                        .map(|trigger| (hero.id, trigger))
                })
                .collect();
            for (id, trigger) in heroes {
                let mode = self
                    .script
                    .as_ref()
                    .and_then(|script| script.get(trigger))
                    .map(|node| node.repeats)
                    .unwrap_or(1);
                self.walk_chain(
                    trigger,
                    mode,
                    None,
                    None,
                    Some(Subject::Hero(id)),
                    &mut actions,
                    &mut fired,
                );
            }
        }

        for id in fired {
            let count = self.script_state.fired.entry(id).or_insert(0);
            *count = count.saturating_add(1);
        }
        for (node, subject, ap) in actions {
            self.script_perform_for(node, subject, ap);
        }
        self.prune_objective_marks();
    }

    /// Raise a thing-event condition on the thing's own trigger tree, as the
    /// original's `FUN_00491be0` does.
    ///
    /// Kinds 3..16 are never polled: the top layer answers them with zero
    /// (`0x491c78`) and the base evaluator sends them to its unhandled arm
    /// (`0x50c7d9`), so a level chain that polls one is false for the whole
    /// level. The event path instead reads the thing's trigger root
    /// (`thing+0x418`), walks the root's sibling chain, and for every node
    /// whose kind byte is `kind` runs that node's child chain with the node's
    /// repeats byte as the mode. The node itself is not tested; the raise is
    /// what makes its children run. A zero repeats byte leaves the node
    /// disabled (`0x4fd060`), so it is skipped, and the decrement after the
    /// child walk never happens because `FUN_00491b30` always answers zero
    /// (`0x491bd1`), so the tree stays armed for the next raise.
    pub(crate) fn script_raise(&mut self, subject: Subject, kind: u8) {
        let Some(root) = self.trigger_root(subject) else {
            return;
        };
        let mut actions = Vec::new();
        let mut fired = Vec::new();
        {
            let Some(script) = self.script.as_ref() else {
                return;
            };
            let mut id = root;
            let mut guard = 0;
            while id != 0 && guard < 4096 {
                guard += 1;
                let Some(node) = script.get(id) else { break };
                if node.kind == kind && node.is_condition() && node.repeats != 0 {
                    self.script_children(
                        node.child,
                        0,
                        node.repeats,
                        None,
                        None,
                        Some(subject),
                        &mut actions,
                        &mut fired,
                    );
                }
                id = node.next;
            }
        }
        for id in fired {
            let count = self.script_state.fired.entry(id).or_insert(0);
            *count = count.saturating_add(1);
        }
        for (node, subject, ap) in actions {
            self.script_perform_for(node, subject, ap);
        }
    }

    /// The trigger root of a thing's own tree, when it has one.
    fn trigger_root(&self, subject: Subject) -> Option<u16> {
        let root = match subject {
            Subject::Creature(id) => self
                .creatures
                .iter()
                .find(|creature| creature.id == id)
                .map(|creature| creature.trigger),
            Subject::Hero(id) => self.hero_trees.get(&id).copied(),
            Subject::ActionPoint(_) | Subject::Player(_) => None,
        }?;
        (root != 0).then_some(root)
    }

    /// Walk one chain from `start`, collecting the actions whose conditions
    /// hold. `ap` is the action point the chain belongs to, when it is the
    /// point's own walk, `ap_id` its authored id, and `subject` the creature
    /// or hero whose tree it is, when it is a placed thing's own walk.
    fn walk_chain(
        &self,
        start: u16,
        mode: u8,
        ap: Option<((i32, i32), (i32, i32))>,
        ap_id: Option<u8>,
        subject: Option<Subject>,
        actions: &mut Vec<(ScriptNode, Option<Subject>, Option<u8>)>,
        fired: &mut Vec<u16>,
    ) {
        let Some(script) = &self.script else {
            return;
        };
        let mut id = start;
        let mut guard = 0;
        while id != 0 && guard < 4096 {
            guard += 1;
            let Some(node) = script.get(id) else { break };
            // A node whose repeats byte is zero is loaded with its state bit
            // clear and never runs (`DKII.exe` 0x4fd060).
            if node.repeats == 0 {
                id = node.next;
                continue;
            }
            if node.is_action() {
                if self.script_action_ready(node, mode) {
                    actions.push((*node, subject, ap_id));
                    fired.push(node.id);
                }
                id = node.next;
                continue;
            }
            if self.script_holds_at(node, ap, subject) {
                fired.push(node.id);
                if node.child != 0 {
                    // A condition's own repeats byte is the mode its child
                    // chain runs under (pushed at 0x50c06b). Conditions stay
                    // live: the decrement after a successful child walk at
                    // 0x50c081 is never reached because the walk answers
                    // zero, so a `repeats = 1` condition keeps gating its
                    // children instead of disabling after one tick. MPD6's
                    // win timer depends on exactly that: the timer sits
                    // under the score condition and must be polled until it
                    // expires.
                    self.script_children(
                        node.child,
                        0,
                        node.repeats,
                        ap,
                        ap_id,
                        subject,
                        actions,
                        fired,
                    );
                }
            }
            id = node.next;
        }
    }

    /// Walk one child list: actions are collected, and a nested condition's
    /// own children run only while it holds. This is the authored AND: the
    /// retail files chain a trigger's conditions through `child`, ending in
    /// the actions that belong to the innermost one.
    fn script_children(
        &self,
        start: u16,
        depth: usize,
        mode: u8,
        ap: Option<((i32, i32), (i32, i32))>,
        ap_id: Option<u8>,
        subject: Option<Subject>,
        actions: &mut Vec<(ScriptNode, Option<Subject>, Option<u8>)>,
        fired: &mut Vec<u16>,
    ) {
        if depth > 32 {
            return;
        }
        let Some(script) = &self.script else {
            return;
        };
        let mut id = start;
        let mut guard = 0;
        while id != 0 && guard < 4096 {
            guard += 1;
            let Some(node) = script.get(id) else {
                break;
            };
            if node.repeats == 0 {
                id = node.next;
                continue;
            }
            if node.is_action() {
                if self.script_action_ready(node, mode) {
                    actions.push((*node, subject, ap_id));
                    fired.push(node.id);
                }
            } else if node.is_condition() && self.script_holds_at(node, ap, subject) {
                fired.push(node.id);
                if node.child != 0 {
                    self.script_children(
                        node.child,
                        depth + 1,
                        node.repeats,
                        ap,
                        ap_id,
                        subject,
                        actions,
                        fired,
                    );
                }
            }
            id = node.next;
        }
    }

    /// Whether an action runs on this walk.
    ///
    /// The walker hands the chain's mode down to each action: with mode 1 the
    /// action's state bit is cleared the first time it runs (`DKII.exe`
    /// 0x50c0dd), while any other mode leaves it enabled, so an action under
    /// a `repeats = 255` condition keeps running while that condition holds.
    /// The action's own repeats byte is a mode for its children, not a count.
    fn script_action_ready(&self, node: &ScriptNode, mode: u8) -> bool {
        mode != 1 || self.script_state.fired.get(&node.id).copied().unwrap_or(0) == 0
    }

    /// Count the player's creatures inside an action point.
    fn creatures_in(&self, id: u8) -> usize {
        let Some((start, end)) = self
            .script
            .as_ref()
            .and_then(|script| script.action_point(id))
        else {
            return 0;
        };
        let (x0, x1) = (start.0.min(end.0), start.0.max(end.0));
        let (y0, y1) = (start.1.min(end.1), start.1.max(end.1));
        self.creatures
            .iter()
            .filter(|creature| {
                creature.at.0 >= x0
                    && creature.at.0 <= x1
                    && creature.at.1 >= y0
                    && creature.at.1 <= y1
            })
            .count()
    }

    /// Whether a condition node's target holds now, in the level's walk.
    pub fn script_holds(&self, node: &ScriptNode) -> bool {
        self.script_holds_at(node, None, None)
    }

    /// Whether a condition holds, with `ap` as its subject when the chain is
    /// an action point's own, and `subject` as its subject when a creature or
    /// hero's tree is running.
    pub(crate) fn script_holds_at(
        &self,
        node: &ScriptNode,
        ap: Option<((i32, i32), (i32, i32))>,
        subject: Option<Subject>,
    ) -> bool {
        if let Some(subject) = subject {
            if let Some(holds) = self.subject_holds(node, subject) {
                return holds;
            }
        }
        if let Some(rect) = ap {
            if let Some(holds) = self.action_point_holds(node, rect) {
                return holds;
            }
        }
        self.script_holds_global(node)
    }

    /// The conditions the top layer answers from the thing whose tree runs
    /// (`FUN_00491c50`). Its switch has exactly three cases that read the
    /// thing: 36 `Creature Health`, 37 `Creature Gold Held` and 49 `Creature
    /// Experience Level`. Everything else — including the default arm at
    /// `0x491db8` — hands `FUN_004bdbb0` the level pointer the thing keeps at
    /// `+0x2a`, so the level's evaluator decides. `None` means the kind is not
    /// one of the three and the level's walk should answer it.
    fn subject_holds(&self, node: &ScriptNode, subject: Subject) -> Option<bool> {
        let op = node.comparison();
        let want = node.value();
        let health_percent = |hp: i32, max: i32| {
            (hp.max(0) as u32)
                .saturating_mul(100)
                .checked_div(max.max(1) as u32)
                .unwrap_or(0)
        };
        match (node.kind, subject) {
            // Creature Health: `100 * hp / (base hp * health row)`, the
            // percentage the level walk also reports, read from this thing.
            (36, Subject::Creature(id)) => {
                let creature = self.creatures.iter().find(|creature| creature.id == id)?;
                Some(compare(
                    health_percent(creature.hp, creature.max_hp()),
                    op,
                    want,
                ))
            }
            (36, Subject::Hero(id)) => {
                let hero = self.heroes.iter().find(|hero| hero.id == id)?;
                Some(compare(health_percent(hero.hp, hero.max_hp), op, want))
            }
            // Creature Experience Level: the byte at `+0x402`, which the
            // health case also uses to index the level's health row.
            (49, Subject::Creature(id)) => {
                let creature = self.creatures.iter().find(|creature| creature.id == id)?;
                Some(compare(creature.level(), op, want))
            }
            // Creature Gold Held: `100 * +0x3fa / (definition +0x69c scaled
            // by the level's gold row at settings + 0x13b)`, compared with
            // the record. The port's treat gold is that carried gold: the
            // manual's "paid in advance" and anything else a creature picks
            // up. A creature whose definition cannot hold gold (Skeleton,
            // Horny) answers false rather than dividing by zero.
            (37, Subject::Creature(id)) => {
                let creature = self.creatures.iter().find(|creature| creature.id == id)?;
                Some(
                    creature
                        .gold_held_percent()
                        .map(|percent| compare(percent, op, want))
                        .unwrap_or(false),
                )
            }
            // Heroes keep their authored bounty in a separate record, not the
            // creature gold field, so a hero's tree answers false.
            (37, _) => Some(false),
            // The player was killed. The original's case `0x4bdbdb` reads the
            // subject player's `KilledByPlayerId` (`+0x132`), refuses while it
            // is zero and, with a nonzero `params[0]`, resolves the killer
            // through the thing table and compares that player's 1-based
            // number, so the parameter selects the killing player.
            (47, Subject::Player(id)) => {
                Some(self.player_was_killed_by(id, node.param_u8(0)))
            }
            _ => None,
        }
    }

    /// Whether one player's heart has fallen, optionally by a named side.
    ///
    /// The original keeps the felling side on the player thing's
    /// `KilledByPlayerId` (`+0x132`): trigger kind 47 (`0x4bdbdb`) returns
    /// false while that word is zero, and otherwise compares the killer's
    /// 1-based player number with the trigger's first parameter (zero matches
    /// any killer). [`World::heart_killed_by`] and [`crate::RivalKeeper::killed_by`]
    /// are that word, keyed by player number (owner 0 is the Keeper's own
    /// `Players.kld` id).
    fn player_was_killed_by(&self, id: u8, by: u8) -> bool {
        let killer = if id == self.keeper_id() {
            self.heart_killed_by
        } else {
            self.rivals
                .iter()
                .find(|rival| rival.id == id)
                .and_then(|rival| rival.killed_by)
        };
        match killer {
            None => false,
            Some(side) => by == 0 || side == by,
        }
    }

    /// The human Keeper's `Players.kld` id, the owner the action point
    /// conditions compare against.
    fn human_player(&self) -> u8 {
        self.keeper_id()
    }

    fn in_rect(rect: ((i32, i32), (i32, i32)), at: (i32, i32)) -> bool {
        let (x0, x1) = (rect.0 .0.min(rect.1 .0), rect.0 .0.max(rect.1 .0));
        let (y0, y1) = (rect.0 .1.min(rect.1 .1), rect.0 .1.max(rect.1 .1));
        at.0 >= x0 && at.0 <= x1 && at.1 >= y0 && at.1 <= y1
    }

    /// The conditions the original evaluates only from an action point's own
    /// walk (`FUN_004a78e0`). `None` means the node is not one of them and the
    /// level's evaluator decides.
    fn action_point_holds(
        &self,
        node: &ScriptNode,
        rect: ((i32, i32), (i32, i32)),
    ) -> Option<bool> {
        let op = node.comparison();
        let want = node.value();
        match node.kind {
            // AP Creature Count: the point's creatures, filtered by owner
            // (`params[1]`), creature kind (`params[2]`) and category
            // (`params[3]`, 6 selects the good creatures, everything else the
            // Keeper's).
            39 => Some(compare(
                self.creatures_in_rect(
                    rect,
                    node.param_u8(1),
                    node.param_u8(2),
                    node.param_u8(3) == 6,
                ),
                op,
                want,
            )),
            // AP Claim Part Of and AP Slab Types are one routine in the
            // original: tiles of one terrain (`params[2]`, a `Terrain.kwd`
            // code) owned by one player (`params[1]`), both optional.
            40 | 42 => Some(compare(
                self.terrain_in_rect(rect, node.param_u8(1), node.param_u8(2)),
                op,
                want,
            )),
            // AP Claim All Of: the same count against the point's own area,
            // with the comparison the original hard-codes to `==`; the
            // record's operator and value are never read.
            41 => {
                let area = (rect.0 .0 - rect.1 .0).abs().saturating_add(1) as u32
                    * (rect.0 .1 - rect.1 .1).abs().saturating_add(1) as u32;
                Some(self.terrain_in_rect(rect, node.param_u8(1), node.param_u8(2)) == area)
            }
            // AP Tag Part Of: how many of the point's tiles the player has
            // tagged for the imps.
            62 => Some(compare(self.tagged_in_rect(rect), op, want)),
            // AP Tag All Of: every tile the terrain lets the player tag is
            // tagged. The original compares with a fixed `>=` and ignores the
            // record's operator and value.
            69 => Some(self.tagged_in_rect(rect) >= self.taggable_in_rect(rect)),
            // A possessed creature entered: a bare event, returned without a
            // comparison.
            70 => Some(self.possessed_in_rect(rect, node.param_u8(1), node.param_u8(2))),
            _ => None,
        }
    }

    fn creatures_in_rect(
        &self,
        rect: ((i32, i32), (i32, i32)),
        player: u8,
        kind: u8,
        heroes: bool,
    ) -> u32 {
        if player != 0 && player != self.human_player() {
            return 0;
        }
        if heroes {
            // `FUN_004a75f0` compares `params[2]` with the good creature's
            // exact species byte (`thing+0x12b`), a `Creatures.kwd` id; zero
            // matches any hero.
            return self
                .heroes
                .iter()
                .filter(|hero| Self::in_rect(rect, hero.at))
                .filter(|hero| {
                    kind == 0
                        || self
                            .hero_species
                            .get(&hero.id)
                            .copied()
                            .unwrap_or_else(|| hero.kind.kwd_index())
                            == kind
                })
                .count() as u32;
        }
        let kind = if kind == 0 {
            None
        } else {
            match self
                .script
                .as_ref()
                .and_then(|script| script.creature_kind(kind))
            {
                Some(kind) => Some(kind),
                None => return 0,
            }
        };
        self.creatures
            .iter()
            .filter(|creature| Self::in_rect(rect, creature.at))
            .filter(|creature| kind.map(|kind| creature.kind == kind).unwrap_or(true))
            .count() as u32
    }

    /// The point's tiles of one terrain owned by one player, as the
    /// original's `FUN_004a7350` counts them.
    ///
    /// Byte 1 is the owner (0 = any) and byte 2 the `Terrain.kwd` code (0 =
    /// any). With both zero the routine returns the point's area outright,
    /// which is what makes Claim All Of pass on a point that names neither.
    /// An owner alone also requires the tile's terrain to carry the
    /// claimable flag; an explicit terrain compares codes instead and adds
    /// the owner test only when one is given.
    fn terrain_in_rect(&self, rect: ((i32, i32), (i32, i32)), player: u8, terrain: u8) -> u32 {
        let (x0, x1) = (rect.0 .0.min(rect.1 .0), rect.0 .0.max(rect.1 .0));
        let (y0, y1) = (rect.0 .1.min(rect.1 .1), rect.0 .1.max(rect.1 .1));
        let area = (x1 - x0 + 1) as u32 * (y1 - y0 + 1) as u32;
        if player == 0 && terrain == 0 {
            return area;
        }
        let mut tiles = 0;
        for y in y0..=y1 {
            for x in x0..=x1 {
                if self.grid.get(x, y).is_none() {
                    continue;
                }
                let code = self.grid.terrain_code(x, y);
                if terrain != 0 {
                    if code != terrain {
                        continue;
                    }
                } else if !crate::terrain_is_claimable(code) {
                    continue;
                }
                if player != 0 && self.grid.owner(x, y) != player {
                    continue;
                }
                tiles += 1;
            }
        }
        tiles
    }

    fn tagged_in_rect(&self, rect: ((i32, i32), (i32, i32))) -> u32 {
        self.dig_orders
            .iter()
            .filter(|at| Self::in_rect(rect, **at))
            .count() as u32
    }

    fn taggable_in_rect(&self, rect: ((i32, i32), (i32, i32))) -> u32 {
        // The original asks the terrain definition's own tag flag; the core's
        // dig order accepts exactly the tiles a single dig would.
        let (x0, x1) = (rect.0 .0.min(rect.1 .0), rect.0 .0.max(rect.1 .0));
        let (y0, y1) = (rect.0 .1.min(rect.1 .1), rect.0 .1.max(rect.1 .1));
        let mut tiles = 0;
        for y in y0..=y1 {
            for x in x0..=x1 {
                if matches!(
                    self.grid.get(x, y),
                    Some(Tile::Rock | Tile::Gold | Tile::Gems | Tile::Portal)
                ) {
                    tiles += 1;
                }
            }
        }
        tiles
    }

    fn possessed_in_rect(&self, rect: ((i32, i32), (i32, i32)), player: u8, kind: u8) -> bool {
        if player != 0 && player != self.human_player() {
            return false;
        }
        let Some(id) = self.possessed else {
            return false;
        };
        let Some(creature) = self.creatures.iter().find(|creature| creature.id == id) else {
            return false;
        };
        if !Self::in_rect(rect, creature.at) {
            return false;
        }
        if kind == 0 {
            return true;
        }
        self.script
            .as_ref()
            .and_then(|script| script.creature_kind(kind))
            .map(|kind| kind == creature.kind)
            .unwrap_or(false)
    }

    /// Whether a condition holds in the level's walk. Conditions 39..42 and
    /// 62, 69 and 70 are absent from every level evaluator's switch: the
    /// original reaches them only through `FUN_004a78e0`, so they are false
    /// here.
    fn script_holds_global(&self, node: &ScriptNode) -> bool {
        let op = node.comparison();
        let want = node.value();
        let got = match node.kind {
            // Flag. Id `0x80` is the level score, not a flag: the base
            // evaluator calls the level's score getter (`vtable+0x33c`)
            // instead of reading `Level+0x2ff0`. Bit 0 of byte 2 also
            // selects the immediate value at `params[4..7]` (set) or another
            // flag named by `params[3]` (clear).
            1 => {
                let id = node.param_u8(1);
                let got = if id == 0x80 {
                    self.score
                } else {
                    self.script_state.flag(id)
                };
                let want = if node.param_u8(2) & 1 == 0 {
                    self.script_state.flag(node.param_u8(3))
                } else {
                    want
                };
                return compare(got, op, want);
            }
            // Timer, in seconds remaining.
            // Timer: the slot is the level time the timer started at, and a
            // zero slot is a timer that never ran (the level clock starts
            // at zero, so its first second cannot start one either — the
            // original's own quirk). Bit 0 of byte 2 compares the clock
            // with the start plus the value; without it the condition
            // compares the slot with the timer byte 3 names. Id `0x10` is
            // not a slot: the base evaluator calls `vtable+0x348`, which is
            // `FUN_004fe0a0`, a plain load of the time limit at
            // `Level+0x632a`, so it compares the seconds left on the limit.
            2 => {
                if node.param_u8(1) == 0x10 {
                    return compare(self.script_state.time_limit.unwrap_or(0), op, want);
                }
                let started = self.script_state.timer(node.param_u8(1));
                if started == 0 {
                    return false;
                }
                if node.param_u8(2) & 1 == 0 {
                    let other = self.script_state.timer(node.param_u8(3));
                    return compare(started, op, other);
                }
                return compare(self.level_seconds(), op, started + want);
            }
            // Creature events 3..16 are raised on the thing's own tree
            // (`FUN_00491be0`), never polled: the top layer answers every one
            // of them with zero (`0x491c78`) and the base evaluator's
            // unhandled arm does the same (`0x50c7d9`). `script_raise` runs
            // the matching node's children; a level chain is false.
            3..=16 => return false,
            // Doors and claimed objects are not modelled either.
            17 | 18 => return false,
            // Player creatures, optionally of one type. `FUN_004bdbb0` case
            // `0x4bdc2d` walks the subject player's own thing list (`[player
            // +0x6]` through the `+0x10` links), or with a creature id in
            // `params[1]` reads that player's per-kind count table through
            // `FUN_004b12c0`. A rival Keeper's army and the map's wild
            // creatures are other owners' lists, so they do not count.
            19 => {
                let kind = self
                    .script
                    .as_ref()
                    .and_then(|script| script.creature_kind(node.param_u8(1)));
                let keeper = self.keeper_id();
                self.creatures
                    .iter()
                    .filter(|creature| !creature.is_rival(keeper))
                    .filter(|creature| kind.map(|kind| creature.kind == kind).unwrap_or(true))
                    .count() as u32
            }
            // Happy and angry creatures. Cases `0x4bdcb3` and `0x4bdd28` walk
            // the same subject-player list, so the count is the Keeper's own.
            20 => {
                let keeper = self.keeper_id();
                self.creatures
                    .iter()
                    .filter(|creature| !creature.is_rival(keeper))
                    .filter(|creature| creature.morale >= 70)
                    .count() as u32
            }
            21 => {
                let keeper = self.keeper_id();
                self.creatures
                    .iter()
                    .filter(|creature| !creature.is_rival(keeper))
                    .filter(|creature| creature.morale <= crate::ANGRY_MORALE)
                    .count() as u32
            }
            // Player creatures killed.
            22 => self.script_state.creatures_killed,
            // Player kills creatures (heroes slain).
            23 => self.heroes_slain,
            // Room slabs. `FUN_004bdbb0` case `0x18` counts the player's
            // room tiles: with a `Rooms.kwd` record in `params[1]` it sums
            // `room+0xa4` over the rooms of that kind through
            // `FUN_004bcf50(kind)`, and with a zero it sums every room in the
            // list. The first tutorial level uses both — `Lair >= 15`,
            // `Hatchery >= 9`, and a zero kind at `<= 10` — so the kind byte
            // filters, and the count is the player's own rooms.
            24 => {
                let kind = node.param_u8(1);
                self.room_list()
                    .iter()
                    .filter(|(record, _)| kind == 0 || *record == kind)
                    .map(|(_, tiles)| tiles.len() as u32)
                    .sum()
            }
            // Rooms built. The original walks the player's room list
            // (`Level+0x36`, each room linking to the next at `room+8`) and
            // counts the entries: `FUN_004bcf10(kind)` does exactly that for
            // the `Rooms.kwd` record named by `params[1]`, and a zero there
            // keeps every room. Two rooms of one kind are two rooms, which
            // the core's per-kind report was not, and the Portal and Heart
            // are rooms of the list.
            25 => {
                let kind = node.param_u8(1);
                self.room_list()
                    .iter()
                    .filter(|(record, _)| kind == 0 || *record == kind)
                    .count() as u32
            }
            // Largest room, in tiles. `FUN_004bdbb0` case `0x1a` walks the
            // same room list, skips a room whose kind byte does not match
            // `params[1]` (zero keeps every room) and keeps the greatest
            // `room+0xa4`: the size is the biggest single room, not the total
            // of every room of a kind.
            26 => {
                let kind = node.param_u8(1);
                self.room_list()
                    .iter()
                    .filter(|(record, _)| kind == 0 || *record == kind)
                    .map(|(_, tiles)| tiles.len() as u32)
                    .max()
                    .unwrap_or(0)
            }
            // Doors and traps. The record names a player, but the core keeps
            // only its own Keeper's count; the other players' authored
            // defences stand in the world without counting as the Keeper's.
            27 => {
                let keeper = self.keeper_id();
                self.doors
                    .iter()
                    .filter(|door| door.owner == keeper)
                    .count() as u32
            }
            28 => {
                let keeper = self.keeper_id();
                self.traps
                    .iter()
                    .filter(|trap| trap.owner == keeper)
                    .count() as u32
            }
            // Keeper spell cast: a bare event hook. The authored record is
            // 1-based in `KeeperSpells.kwd`; a zero player byte means any
            // player, and the campaign's human Keeper is player 3.
            29 => {
                let player = node.param_u8(3);
                if player != 0 && player != 3 {
                    return false;
                }
                return self.script_state.keeper_spell_casts(node.param_u8(1)) > 0;
            }
            // Gold.
            30 => self.gold,
            // Gold mined.
            31 => self.gold_mined,
            // Mana.
            32 => self.mana,
            // Player destroys: heroes slain.
            33 => self.heroes_slain,
            // Level time in seconds.
            34 => self.level_seconds(),
            // Every creature on the level.
            35 => (self.creatures.len() + self.heroes.len()) as u32,
            // The most wounded creature's hit points.
            36 => self
                .creatures
                .iter()
                .map(|creature| {
                    (creature.hp.max(0) as u32)
                        .saturating_mul(100)
                        .checked_div(creature.max_hp().max(1) as u32)
                        .unwrap_or(0)
                })
                .min()
                .unwrap_or(0),
            // Creature gold held: not modelled.
            37 => return false,
            // Action point occupancy, claim and tag counts belong to the
            // point's own walk; the level's evaluator has no case for them.
            39..=42 | 62 | 69 => return false,
            // Party created.
            43 => self.script_state.parties_spawned.len() as u32,
            // Party members killed, optionally of one authored party. The
            // original subtracts every thing still in the level whose party
            // byte matches, and a corpse remains a thing until its rot
            // health reaches zero, so a dead body holds the count back.
            44 => {
                let party = node.param_u8(1);
                let corpses = self
                    .dead_bodies
                    .iter()
                    .filter(|body| body.party == Some(party))
                    .count() as u32;
                self.script_state
                    .party_kills(party)
                    .saturating_sub(corpses)
            }
            // Party members captured.
            45 => self.script_state.party_captures(node.param_u8(1)),
            // Level payday: a periodic event, not a state to compare.
            46 => {
                return self.tick != 0 && self.tick % self.payday_interval == 0;
            }
            // The player was killed: `0x4bdbdb` reads the subject player's
            // `KilledByPlayerId` (`+0x132`), refuses while it is zero and,
            // with a nonzero `params[0]`, matches the killer's 1-based player
            // number. The level's own chain is evaluated against the local
            // Keeper, the player its level pointer belongs to; a per-player
            // chain answers for its own player in `subject_holds`.
            47 => return self.player_was_killed_by(self.keeper_id(), node.param_u8(0)),
            // A GUI palette button was pressed: [object kind][1-based record].
            // The shipped kinds are 1 room, 2 creature, 3 door, 4 trap and
            // 5 spell, matching the Flash Button action's own ids.
            53 => {
                return self
                    .script_state
                    .gui_button_presses(node.param_u8(0), node.param_u8(1))
                    > 0;
            }
            // Portal gems, creature experience events, sacking, introduction
            // and the remaining GUI hooks: not modelled.
            48 | 49 | 51 | 54 | 55 | 61 | 63 | 66 | 75 => {
                return false;
            }
            // The player's grouped creatures. `FUN_004bdbb0` case 0x49
            // (`0x4be58b`) reads the dword at `player+0x47b`, the counter the
            // grouping code increments at `0x508c0c` and `0x50acce`, clears
            // at `0x48601f` and decrements when a member leaves the set at
            // `0x50ad3d`; the record's own operator and value compare against
            // it. The port counts the living Keeper creatures in its group,
            // so a member that died no longer holds the count up.
            73 => self.group_count(),
            // The player's dying creatures. `FUN_004bdbb0` case 0x4a
            // (`0x4bde09`) walks the player's list and counts the creatures
            // carrying the dying bit `0x200000` of `+0x3e5`, the bit the
            // death path sets beside the kind-16 raise (`0x483d4d`). The
            // port removes a creature in the tick its health reaches zero,
            // so it never holds one mid-death and reports zero; a `<`/`<=`
            // record compares against that zero instead of failing outright.
            74 => 0,
            // Creatures at a given experience level. `FUN_004bdbb0` case 0x34
            // (`0x4bdecf`) takes the level from `params[3]` (`shr edx,0x18`)
            // and the count from the u32 value at `params[4..7]`; the byte at
            // `params[1]` is never read, so there is no creature-kind filter.
            // The three shipped records are `>= 20 at level 4` (mpd4),
            // `>= 1 at level 8` (mpd3) and `>= 1 at level 2` (level 2). It
            // walks the subject player's own thing list and skips a creature
            // whose definition sets bit 0 of `+0x686`, the good-creature bit,
            // which this Keeper's own list does not reach.
            52 => {
                let level = u32::from(node.param_u8(3));
                let keeper = self.keeper_id();
                self.creatures
                    .iter()
                    .filter(|creature| !creature.is_rival(keeper))
                    .filter(|creature| creature.level() >= level)
                    .count() as u32
            }
            // The dungeon was breached: a hero stands at the heart.
            56 => self
                .heroes
                .iter()
                .filter(|hero| {
                    (hero.at.0 - self.heart_at.0).abs() + (hero.at.1 - self.heart_at.1).abs() <= 2
                })
                .count() as u32,
            // A player breached an enemy wall. The original's event source is
            // not recovered; the port counts the human Keeper's digs through a
            // wall tile that borders another player's ground, so a level that
            // watches for an incursion makes progress on one.
            57 => self.script_state.walls_breached,
            // A creature entered an action point.
            50 => self.creatures_in(node.param_u8(1)) as u32,
            // Grouping and gem counters: not modelled.
            67 => return false,
            // The player's room furniture of one kind. `FUN_004bdbb0` case
            // `0x44` walks the same room list condition 26 reads, keeps the
            // rooms whose kind byte at `room+0x18` matches `params[1]` (zero
            // keeps every room) and sums the furniture counter at
            // `room+0x64`, which [`World::furniture_of_kind`] reproduces.
            // `room+0x64` is `FUN_004d8fc0`'s per-kind measure, so the Portal
            // contributes zero and the Heart its tiles. All five shipped
            // records name the Library, Training Room and Workshop and compare
            // with one; only a single-tile Workshop or Casino on the
            // unfurnished parity would differ.
            68 => self.furniture_of_kind(node.param_u8(1)),
            // Party members incapacitated. `FUN_004bdbb0` case `0x40` starts
            // from the party's authored roster (sixteen slots at
            // `Level + party*0x82 + 0xc35`, a slot counting when its first
            // byte is nonzero) and subtracts the members still present, so a
            // member counts once it is down, killed or captured. It skips a
            // thing whose `+0x28` equals `DAT_006dd5d4` (a corpse) and every
            // thing with bit `0x200000` of `+0x3e5` set, which is why a corpse
            // that case `0x2c` still sees does not hold case `0x40` back. The
            // core counts the fates it observed, skips its dead bodies the
            // same way, and remembers a `Turncoat` convert as still in its
            // roster.
            64 => self.party_incapacitated(node.param_u8(1)),
            // A possessed creature entered: the point's own walk owns it.
            70 => return false,
            // The player's slap count. The human Keeper is player 3 in
            // `Players.kld`; the shipped records leave the player byte zero
            // for the local player. Secret level 1 loses the realm at exactly
            // eleven slaps and a melee map sets a flag at fifty, so the node
            // compares a running count, not a bare event.
            71 => {
                let player = node.param_u8(1);
                if player != 0 && player != 3 {
                    return false;
                }
                self.script_state.slaps
            }
            // A creature was picked up or put down with the hand.
            58 | 65 => return self.script_state.creatures_picked_up > 0,
            59 => return self.script_state.creatures_dropped > 0,
            // A player creature was slapped.
            60 => return self.script_state.slaps > 0,
            // GUI transition ends: the opening screen is gone. The native
            // evaluator reads the front end's screen object — the briefing
            // overlay's state words at `+0xdd8`, `+0xdfa` and `+0xe20` are
            // zero and the screen id at `+0xda8` is not the in-level
            // `0x12`. The core has no front end of its own, so the front end
            // reports the same fact on `ScriptState`.
            72 => u32::from(self.script_state.transition_ended),
            _ => return false,
        };
        compare(got, op, want)
    }

    /// Perform an action node in a walk with no subject.
    #[cfg(test)]
    fn script_perform(&mut self, node: ScriptNode) {
        self.script_perform_for(node, None, None);
    }

    /// Perform an action node. `subject` is the creature or hero whose own
    /// tree fired it, when that is where it came from, and `ap` the authored
    /// id of the action point whose chain fired it, when it is the point's
    /// own walk.
    fn script_perform_for(
        &mut self,
        node: ScriptNode,
        subject: Option<Subject>,
        ap: Option<u8>,
    ) {
        match node.kind {
            1 => {
                // Create creature: `[creature][player][level][flags][x u16]
                // [y u16]`. `FUN_0050c980` case 1 takes a `Creatures.kwd` id
                // from `params[0]`, the player's record from `params[1]`,
                // levels the new creature once per point in `params[2]`
                // (`FUN_00483630`) and hands `params[4..7]`'s tile to
                // `FUN_0050d960`, so the creature appears where the author
                // drew it, not at the heart. The byte in `params[3]` is not a
                // list of attributes: case 1 shifts it bit by bit into the
                // behaviour setters `FUN_00486040`/`4860d0`/`486100`/`486130`/
                // `486160`/`486190`, which drive bits of the thing's byte at
                // `+0x462`, and into `FUN_004861c0`/`486200`, which drive bits
                // 7 and 9 of the word at `+0x3e9`; bit 1 is not read. The
                // setters store each bit's value, clearing the default bits
                // when the parameter leaves them zero. Records for other
                // players are an enemy keeper's creatures, and FreeDKII has
                // no keeper AI to give them to.
                let creature = node.param_u8(0);
                let player = node.param_u8(1);
                let level = node.param_u8(2);
                let at = (node.param_u16(4) as i32, node.param_u16(6) as i32);
                if player != self.keeper_id() {
                    return;
                }
                let Some(kind) = self
                    .script
                    .as_ref()
                    .and_then(|script| script.creature_kind(creature))
                else {
                    return;
                };
                let id = self.spawn_creature_at(kind, at, level);
                let flags = node.param_u8(3);
                if let Some(spawned) = self.creatures.iter_mut().find(|c| c.id == id) {
                    let bit = |n: u8| flags & (1 << n) != 0;
                    spawned.brain.set_flags_462_bit(0, bit(0));
                    spawned.brain.set_flags_3e9_bit(7, bit(0));
                    spawned.brain.set_flags_3e9_bit(9, bit(2));
                    spawned.brain.set_flags_462_bit(3, bit(3));
                    spawned.brain.set_flags_462_bit(4, bit(4));
                    spawned.brain.set_flags_462_bit(5, bit(5));
                    spawned.brain.set_flags_462_bit(6, bit(6));
                    spawned.brain.set_flags_462_bit(7, bit(7));
                }
                self.log(format!(
                    "The script sends a {} to ({}, {}).",
                    kind.name(),
                    at.0 + 1,
                    at.1 + 1
                ));
            }
            2 => {
                // Create Portal Gem: `[object][player][0][0][x u16][y u16]`.
                // `FUN_0050c980` case 2 looks the object's type up in
                // `params[0]`, the player's record in `params[1]`, and the
                // tile in `params[4..7]`; it converts the tile to its centre
                // and calls `FUN_004ae5f0(type, player record, tile, ...)`.
                // Every shipped record names `Objects.kwd` 28 for the Good
                // Player. The core keeps the object as a loose Gem; the
                // executable's pickup path is not recovered, so the Gem stays
                // where it was placed rather than being claimed by a guess.
                let object = node.param_u8(0);
                let player = node.param_u8(1);
                let at = (node.param_u16(4) as i32, node.param_u16(6) as i32);
                if object != 28 || player == 0 || self.grid.get(at.0, at.1).is_none() {
                    self.note_ignored(2);
                    return;
                }
                self.portal_gems.push(crate::PortalGem {
                    at,
                    owner: player,
                });
                self.log(format!(
                    "A Portal Gem appears at ({}, {}).",
                    at.0 + 1,
                    at.1 + 1
                ));
            }
            4 | 5 => {
                // Display objective / information.
                let text = self
                    .script
                    .as_ref()
                    .and_then(|script| script.text(node.param_u32(0)))
                    .map(str::to_string);
                let Some(text) = text else { return };
                if node.kind == 4 {
                    self.script_state.objective.push(text.clone());
                    if self.script_state.objective.len() > 8 {
                        self.script_state.objective.remove(0);
                    }
                } else {
                    self.script_state.information.push(text.clone());
                    if self.script_state.information.len() > 32 {
                        self.script_state.information.remove(0);
                    }
                }
                self.log(text);
            }
            6 => {
                // Make an object available: `[player][class][id][flag]`.
                // `DKII.exe` 0x50c980 case 6 switches on the class byte and
                // calls one of five `Make` routines with `1` when the flag
                // byte is zero and `3` otherwise — the hidden and available
                // states the realm's availability table stores. The class
                // byte is not the availability variable's kind, where traps
                // are 3 and doors 4: the shipped realms ask class 3 for ids
                // 1..6 and class 4 for ids 1..11, and only doors (six
                // buildable rows) before traps (eleven) fits that, and the
                // GUI button kinds condition 53 reads agree. Room ids are
                // raw `Rooms.kwd` records, so the portal, heart and bridges
                // arrive here too and are not buildable.
                let player = node.param_u8(0);
                let class = node.param_u8(1);
                let id = node.param_u8(2);
                let available = node.param_u8(3) != 0;
                if player != 0 && player != self.keeper_id() {
                    return;
                }
                match class {
                    1 => match RoomKind::from_kwd_index(id as u32) {
                        Some(room) => {
                            if available {
                                self.make_room_available(room);
                            } else {
                                self.hide_room(room);
                            }
                        }
                        None => self.log(format!(
                            "The script opens room record {id}, which is not a buildable room."
                        )),
                    },
                    2 => match self
                        .script
                        .as_ref()
                        .and_then(|script| script.creature_kind(id))
                    {
                        Some(kind) => {
                            self.set_creature_available(kind, available);
                        }
                        None => self.log(format!(
                            "The script changes creature record {id}, which is not a Keeper creature."
                        )),
                    },
                    3 => match DoorKind::from_kwd_index(id) {
                        Some(kind) => {
                            self.set_door_available(kind, available);
                        }
                        None => self.log(format!(
                            "The script changes door record {id}, which the door table does not hold."
                        )),
                    },
                    4 => match TrapKind::from_kwd_index(id) {
                        Some(kind) => {
                            self.set_trap_available(kind, available);
                        }
                        None => self.log(format!(
                            "The script changes trap record {id}, which is not a buildable trap."
                        )),
                    },
                    5 => match Spell::from_kwd_index(id) {
                        Some(spell) => {
                            self.set_spell_available(spell, available);
                        }
                        None => self.log(format!(
                            "The script changes spell record {id}, which FreeDKII does not model."
                        )),
                    },
                    _ => self.log(format!(
                        "The script makes object {id} of class {class} available to player {player}."
                    )),
                }
            }
            7 => {
                // Flag arithmetic: `[flag][operator][0][0][value]`. The
                // operator's bits choose both the operation and the
                // operand (`DKII.exe` 0x50cf1a for the flags, 0x50ceb5 for
                // the score): bit 3 assigns, else bit 4 adds, else
                // subtracts, and bit 1 takes the immediate in `params[4..7]`
                // instead of the byte value of the flag `params[4]` names.
                // The shipped records use 0x0A assign (1,118), 0x12 add
                // (218), 0x0C assign another flag (2) and 0x14 add another
                // flag (2) — adding a flag to itself is the double. Id
                // `0x80` is not a flag but the level score
                // (`Level+0x6322`, "LevelScore" in the world dump), so the
                // same bits move the 32-bit score instead.
                let id = node.param_u8(0);
                let operator = node.param_u8(1);
                let operand = if operator & 0x02 != 0 {
                    if id == 0x80 {
                        node.value()
                    } else {
                        node.param_u8(4) as u32
                    }
                } else {
                    self.script_state.flag(node.param_u8(4))
                };
                let current = if id == 0x80 {
                    self.score
                } else {
                    self.script_state.flag(id)
                };
                let result = if operator & 0x08 != 0 {
                    operand
                } else if operator & 0x10 != 0 {
                    current.wrapping_add(operand)
                } else {
                    current.wrapping_sub(operand)
                };
                if id == 0x80 {
                    self.score = result;
                } else if let Some(flag) = self.script_state.flags.get_mut(id as usize) {
                    *flag = result & 0xff;
                }
            }
            8 => {
                // Initialize a timer: the slot keeps the level time it
                // started at and no duration (`DKII.exe` 0x50cfb0 reads the
                // clock, 0x50cfbf writes the slot, and the other bytes are
                // never read).
                let id = node.param_u8(0);
                let started = self.level_seconds();
                if let Some(timer) = self.script_state.timers.get_mut(id as usize) {
                    *timer = started;
                }
            }
            9 => {
                // Flash a GUI palette button: [object kind][1-based record],
                // the same pair `GUI Button Pressed` reports. A button is not
                // an area on the map, so it must not join the flashed action
                // points the viewport outlines.
                let kind = node.param_u8(0);
                let id = node.param_u8(1);
                if kind != 0 && id != 0 && !self.script_state.flashed_buttons.contains(&(kind, id))
                {
                    self.script_state.flashed_buttons.push((kind, id));
                }
                self.log(format!("The script flashes button {id} of kind {kind}."));
            }
            16 => {
                // Flash an action point so the player can find it.
                let id = node.param_u8(0);
                if !self.script_state.revealed.contains(&id) {
                    self.script_state.revealed.push(id);
                }
            }
            10 => {
                // Win the level.
                if self.outcome.is_none() {
                    self.outcome = Some(Outcome::Victory);
                    self.campaign_complete = self.level + 1 >= CAMPAIGN_LEVELS;
                    self.event(crate::GameEvent::Victory);
                    self.log("The realm is yours.");
                }
            }
            11 => {
                // Lose the level.
                if self.outcome.is_none() {
                    self.outcome = Some(Outcome::Defeat);
                    self.event(crate::GameEvent::Defeat);
                    self.log("The realm is lost.");
                }
            }
            12 | 13 => {
                self.log(if node.kind == 12 {
                    "Sub-objective complete."
                } else {
                    "Sub-objective failed."
                });
            }
            14 => {
                // Create a hero party.
                self.spawn_party(node);
            }
            15 => {
                // Set a creature's objective.
                self.set_objective(node);
            }
            17 => {
                // Reveal an action point so the viewport outlines it.
                let id = node.param_u8(0);
                if !self.script_state.revealed.contains(&id) {
                    self.script_state.revealed.push(id);
                }
            }
            18 => {
                // Set Alliance: `[player A][player B][mode]`. The handler at
                // `0x50c980` case 0x12 writes the mode byte into both
                // players' records; zero allies the pair, anything else
                // clears it. The record is symmetric, so the pair is stored
                // smallest-first and once.
                let (a, b) = (node.param_u8(0), node.param_u8(1));
                if a == b {
                    return;
                }
                let pair = (a.min(b), a.max(b));
                self.script_state.alliances.retain(|&set| set != pair);
                if node.param_u8(2) == 0 {
                    self.script_state.alliances.push(pair);
                }
            }
            26 | 27 => {
                // Zoom to and rotate around an action point. The point id is
                // the first parameter; the original centres the camera on the
                // point's rectangle (`FUN_004be6b0` cases 0x1a and 0x1b). The
                // shipped rotate records add the turn: `[id][0][angle u16]
                // [seconds u32]`, e.g. `[14, 0, 180, 0, 4, 0, 0, 0]` is a half
                // turn over four seconds. The angle is in units of a full
                // `0x168` turn, so 180 is 180 degrees and 360 wraps to none.
                let id = node.param_u8(0);
                if let Some((start, end)) = self
                    .script
                    .as_ref()
                    .and_then(|script| script.action_point(id))
                {
                    self.script_state.camera_target =
                        Some(((start.0 + end.0) / 2, (start.1 + end.1) / 2));
                }
                if node.kind == 27 {
                    let degrees = i32::from(node.param_u16(2)) % 360;
                    let millis = node.param_u32(4).saturating_mul(1000);
                    self.script_state.camera_rotation = Some((degrees, millis));
                }
            }
            31 => {
                // Follow a camera path: `[path id][action point][once]`. The
                // original posts message 0x73 with the action point's centre,
                // the path id and bit 31 set when the third byte is nonzero
                // (`FUN_004be6b0` case 0x1f). Every shipped record carries an
                // action point that resolves; a path with no point, or no
                // such point, is left for the front end to ignore.
                let path = node.param_u8(0);
                let id = node.param_u8(1);
                let once = node.param_u8(2) != 0;
                if let Some((start, end)) = self
                    .script
                    .as_ref()
                    .and_then(|script| script.action_point(id))
                {
                    self.script_state.camera_target =
                        Some(((start.0 + end.0) / 2, (start.1 + end.1) / 2));
                    self.script_state.camera_path = Some((path, id, once));
                }
            }
            22 => {
                // Alter one tile of terrain: `[terrain][player][0][0][x u16]
                // [y u16]`. The original compares the tile's terrain byte
                // with the first parameter and, when it differs, writes that
                // terrain to the tile — `DKII.exe` 0x50d278 tests
                // `tile->terrain == params[0]` before the write — and the
                // second parameter indexes the player array 1-based. The
                // shipped records use terrains 2 rock, 3 water, 5 lava, 8
                // claimed path, 9 reinforced wall and 17 wooden bridge, with
                // players 2, 3 and 4. Earlier code read the first number as a
                // mode and the second as an action point and filled that
                // whole area with dirt; this is one tile, exactly as authored.
                let terrain = node.param_u8(0);
                let player = node.param_u8(1);
                let x = node.param_u16(4) as i32;
                let y = node.param_u16(6) as i32;
                if self.grid.get(x, y).is_some() {
                    self.grid.set(x, y, crate::tile_for(terrain));
                    self.grid.set_terrain_code(x, y, terrain);
                    // Player 2 is the maps' neutral slot; the rest are real
                    // players, and the tile becomes theirs.
                    self.grid
                        .set_owner(x, y, if player == 2 { 0 } else { player });
                }
                self.log(format!(
                    "The script sets the terrain at ({x}, {y}) to {terrain} for player {player}."
                ));
            }
            23 => {
                // Set a time limit, in seconds.
                let seconds = node.value().max(1);
                self.script_state.time_limit = Some(seconds);
                self.log(format!("Time limit: {seconds} seconds."));
            }
            24 => {
                // Play a speech, with its subtitle. The id addresses the
                // level's own lines first, then the shared narrator table.
                let id = node.param_u32(0);
                self.script_state.speeches.push(id);
                if self.script_state.speeches.len() > 64 {
                    self.script_state.speeches.remove(0);
                }
                if let Some(text) = self
                    .script
                    .as_ref()
                    .and_then(|script| script.speech_line(id))
                {
                    let text = text.to_string();
                    self.log(text);
                }
            }
            28 => {
                // Generate a creature: `[Creatures.kwd id][level]`. The
                // player performer (`DKII.exe` 0x4be6b0 case 0x1c) calls
                // `FUN_004d1d30(params[0], params[1])`, which walks the chain
                // of things owned by the player for one whose type byte is 3
                // (the portal: its tile is at `+0x2d/+0x2e` and its species at
                // `+0x1d`), spawns one creature there with `FUN_004d1de0` and
                // raises it with `FUN_00483630` until it reaches the authored
                // level. `FUN_004d1d30` sets player `+0x76` bit 0x400 around
                // the call and restores it afterwards, so this action still
                // spawns while action 37 has the portal closed. The ten
                // shipped nodes name records 3, 5, 7, 10, 12 and 24 with level
                // 1 or 3, so the second byte is the experience level.
                let creature = node.param_u8(0);
                let level = node.param_u8(1).max(1);
                if let Some(kind) = self
                    .script
                    .as_ref()
                    .and_then(|script| script.creature_kind(creature))
                {
                    // A map with no claimed portal falls back to the gate the
                    // way the rest of the core does.
                    let at = self
                        .grid
                        .find_nearest(self.heart_at, crate::Tile::ClaimedPortal)
                        .unwrap_or(self.gate_at);
                    self.spawn_creature_at(kind, at, level);
                }
            }
            32 => {
                // Collapse the hero gate.
                self.grid
                    .set(self.gate_at.0, self.gate_at.1, crate::Tile::Rock);
                self.log("A hero gate collapses.");
            }
            34 => {
                // Set Music Level: `FUN_004be6b0` case 0x22 (`0x4be9bd`) calls
                // the game's vtable slot `+0x264` — `0x4fd680`, which only
                // reads the current-player word at `+0x62c3` — discards the
                // result and returns success. It reads no parameter at all, so
                // there is no music level to record; the action is a no-op in
                // this build (both shipped records store 1).
                self.note_ignored(34);
            }
            37 => {
                // Set Portal Status: `FUN_004be6b0` case 0x25 sets or clears bit
                // 0x400 of the player word at `+0x76` and touches no tile. The
                // old arm flipped every Portal tile to ClaimedPortal and back,
                // which changed pathing and showed other players' portals as
                // taken; keep the flag instead.
                self.script_state.portal_status = node.param_u8(0) != 0;
            }
            // Set Widescreen Mode: `FUN_004be6b0` case 0x26 (`0x4be9fd`).
            // The case acts only for the current player (the vtable +0x264
            // getter matches), posts the front end message 0x74 with a one, a
            // zero, a zero and the player id, then calls the screen object's
            // vtable slot 0x38 when the first parameter is one and slot 0x34
            // otherwise. The level intro (`0x4b5fbc`) sends the same message
            // and calls slot 0x38 to start its fly-in, so the pair is the
            // widescreen on/off switch. Every campaign record stores 0 or 1.
            38 => self.script_state.widescreen = node.param_u8(0) == 1,
            // Set Slaps Limit: `FUN_004be6b0` case 0x32 (`0x4beace`) pushes
            // the record's dword at `+4` (`params[1..5]`) through the level's
            // vtable slot `+0x36c`; the setter `0x4fe2d0` stores it at
            // `Level+0x6338`, where the getter `0x4fe2c0` and the HUD read it.
            50 => self.script_state.slap_limit = node.param_u32(1),
            // Alter Speed: `FUN_00491e30` case 0x21 calls
            // `FUN_00480ce0(params[0] != 0, 0)`, which stores the mode at
            // `Level + 0x3ba` and asks the renderer for the level's matching
            // rate (`+0x5b4`/`+0x5b8` in its definition). The action only
            // ever asks for normal or fast.
            33 => {
                self.script_state.speed = Some(u8::from(node.param_u8(0) != 0));
            }
            // Creature moods, system messages and timer speech are the three
            // bits the original keeps in one level byte (`Level + 0x6321`,
            // `FUN_0050c980` cases 0x2c, 0x2d and 0x33). Each case writes
            // `(params[0] == 1) << bit` into that byte, so a first parameter
            // of two clears its bit rather than setting it.
            44 => self.set_toggle(0, node.param_u8(0)),
            45 => self.set_toggle(1, node.param_u8(0)),
            51 => self.set_toggle(2, node.param_u8(0)),
            47 => {
                self.log(format!(
                    "The script points at the next room type, {}.",
                    node.param_u8(1)
                ));
            }
            49 => {
                // Change room owner: `[0][player][0][0][x u16][y u16]`, the
                // tile 1-based. `FUN_0050c980` case 0x31 (handler `0x50d63b`)
                // resolves the thing on that tile and calls the room's
                // `SetOwner` (`0x4da790`), which rewrites the room's own
                // `+0x1d` PlayerId and moves it between the players' `+0x36`
                // room lists. That call never touches tiles; the core has no
                // room entity, so the tile flood below is its stand-in.
                let player = node.param_u8(1);
                let x = node.param_u16(4) as i32 - 1;
                let y = node.param_u16(6) as i32 - 1;
                self.change_room_owner(x, y, player);
            }
            // Make Hungry: `FUN_00491e30` case 0x1d (`0x49203d`). Only a
            // creature's own tree reaches it: the top layer is entered from
            // `FUN_00491b30(creature, creature+0x418, creature+0x4ec)` in the
            // creature tick, so the action feeds the creature whose tree
            // fired. The argument at `0x492097` is the definition's hunger
            // step byte (`+0x66d`, `Creatures.kwd +0xF4E`) scaled by level row
            // 9, which is exactly the threshold the hungry check tests
            // (`0x45415a`), and `FUN_00472a10` is `HungerNeed (+0x299) += arg`.
            // The action therefore makes a fed creature hungry at once; the
            // port's 0..100 hunger bar keeps that outcome as the threshold
            // its tick already uses. A step of 0 switches hunger off, which is
            // why the action does nothing for the Imp, the undead and the
            // Stone Knight.
            29 => {
                let Some(Subject::Creature(id)) = subject else {
                    self.note_ignored(29);
                    return;
                };
                let Some(index) = self.creatures.iter().position(|c| c.id == id) else {
                    return;
                };
                if self.creatures[index].kind.hunger_step() == 0 {
                    return;
                }
                self.creatures[index].hunger =
                    self.creatures[index].hunger.max(crate::HUNGER_LIMIT);
            }
            // Show Health Flower: `FUN_00491e30` case 0x1e stores one
            // player-level expiry, `player+0x4aa = now + params[0] *
            // DAT_006dd618`. The shipped tutorial raises it for 60 seconds
            // above the imps while the voice explains the petals, so the
            // port keeps the same count and the GUI draws the flowers while
            // it runs. No subject is involved: the field belongs to the
            // player, not to a thing's tree.
            30 => {
                self.script_state.health_flower = u32::from(node.param_u8(0))
                    .saturating_mul(crate::TICKS_PER_SECOND);
            }
            // Display Text String: the middle performer's case calls the
            // current-player getter and returns without reading a parameter,
            // so the original performs this action as a no-op.
            25 => {}
            // Set Fight Flag: `FUN_00491e30` case 0x24 (`0x49217d`). Only
            // `params[0] == 1` sets bit 0 of the subject's `+0x462`; every
            // other value clears it. The subject is the thing whose tree fired.
            36 => {
                let Some(subject) = subject else {
                    self.note_ignored(36);
                    return;
                };
                let set = node.param_u8(0) == 1;
                match subject {
                    Subject::Creature(id) => {
                        if let Some(creature) =
                            self.creatures.iter_mut().find(|c| c.id == id)
                        {
                            creature.brain.set_flags_462_bit(0, set);
                        } else {
                            self.note_ignored(36);
                        }
                    }
                    Subject::Hero(id) => {
                        if let Some(hero) = self.heroes.iter_mut().find(|h| h.id == id) {
                            hero.brain.set_flags_462_bit(0, set);
                        } else {
                            self.note_ignored(36);
                        }
                    }
                    Subject::ActionPoint(_) | Subject::Player(_) => {
                        self.note_ignored(36);
                    }
                }
            }
            // Remove From Map: `FUN_00491e30` case 0x23. The case clears bit
            // 0x20 and sets bit 0x40 of `Level+0x3e5` and calls the level's
            // vtable slot 0x20, which for a creature is `FUN_00458ec0`: the
            // thing leaves the level's list. Only a placed thing's own tree
            // reaches the top layer, so the subject is the thing that goes.
            35 => {
                let Some(subject) = subject else {
                    self.note_ignored(35);
                    return;
                };
                // The two shipped trees that attach the Gem and remove their
                // thing both do it from the holder's own chain, so a removed
                // holder must not leave a stale entry behind. The original's
                // vtable slot 0x20 takes the thing out of the level and its
                // carried object stays behind; the core has no dropped-object
                // things, so the Gem is secured as it is when its holder falls.
                if self.gem_carriers.remove(&subject) {
                    self.gem_claimed = true;
                    self.log("The Portal Gem is left where its holder stood.");
                }
                if let Subject::Hero(id) = subject {
                    self.hero_trees.remove(&id);
                }
                match subject {
                    Subject::Creature(id) => {
                        if let Some(index) = self.creatures.iter().position(|c| c.id == id) {
                            let creature = self.creatures.remove(index);
                            self.log(format!("A {} leaves the map.", creature.kind.name()));
                        }
                    }
                    Subject::Hero(id) => {
                        if let Some(index) = self.heroes.iter().position(|hero| hero.id == id) {
                            let hero = self.heroes.remove(index);
                            self.log(format!("A {} leaves the map.", hero.kind.name()));
                        }
                    }
                    Subject::ActionPoint(_) | Subject::Player(_) => {}
                }
            }
            // Attach Portal Gem: `FUN_00491e30` case 0x14 (`0x491f22`). The
            // case creates a thing of class 0x1c at the subject's position
            // (`FUN_004ae5f0`), gives it the subject's type word (`+0x28`),
            // attaches it with `FUN_00483860` — which stores its id at the
            // subject's `+0x3c2` — and sets bit 1 of the subject's `+0x92`.
            // The editor names the action Attach Portal Gem, and the shipped
            // good-creature and party trees use it on the members that carry
            // each realm's Gem. The core keeps no carried-object things, so
            // it records the subject as a Gem holder.
            20 => {
                let Some(subject) = subject else {
                    self.note_ignored(20);
                    return;
                };
                let name = match subject {
                    Subject::Creature(id) => self
                        .creatures
                        .iter()
                        .find(|creature| creature.id == id)
                        .map(|creature| creature.kind.name()),
                    Subject::Hero(id) => self
                        .heroes
                        .iter()
                        .find(|hero| hero.id == id)
                        .map(|hero| hero.kind.name()),
                    Subject::ActionPoint(_) | Subject::Player(_) => None,
                };
                let Some(name) = name else { return };
                if self.gem_carriers.insert(subject) {
                    self.log(format!("A {name} takes up the Portal Gem."));
                }
            }
            // Force First Person: `FUN_00491e30` case 0x15 (`0x491f7c`). The
            // case refuses a thing already held (bit 0x80 of the thing's
            // `+0x3e5`), calls `FUN_00485fd0(thing, 1)` and posts the front
            // end's first-person message. Only a dungeon creature can be
            // possessed; a hero subject is recorded as unperformed.
            21 => {
                let Some(Subject::Creature(id)) = subject else {
                    self.note_ignored(21);
                    return;
                };
                if self.possessed_creature() == Some(id) {
                    return;
                }
                let name = self
                    .creatures
                    .iter()
                    .find(|creature| creature.id == id)
                    .map(|creature| creature.kind.name());
                let Some(name) = name else { return };
                self.note_possession(id);
                self.log(format!("You look through the eyes of a {name}."));
            }
            // Zoom To: `FUN_00491e30` case 0x2b (`0x492289`). The case reads
            // the thing's fixed-point position — `+0x1a` x and `+0x1e` y,
            // 12.12 — shifts each down to a tile and posts the viewport a
            // zoom message carrying the tile and the thing's id at `+0x4`,
            // the same request action 26 makes for an action point. Only a
            // thing's own tree reaches the top layer, so the subject is the
            // thing to look at.
            43 => {
                let Some(subject) = subject else {
                    self.note_ignored(43);
                    return;
                };
                let at = match subject {
                    Subject::Creature(id) => self
                        .creatures
                        .iter()
                        .find(|creature| creature.id == id)
                        .map(|creature| creature.at),
                    Subject::Hero(id) => self
                        .heroes
                        .iter()
                        .find(|hero| hero.id == id)
                        .map(|hero| hero.at),
                    Subject::ActionPoint(_) | Subject::Player(_) => None,
                };
                if let Some(at) = at {
                    self.script_state.camera_target = Some(at);
                }
            }
            // Make Objective: two performers keep the same six slots.
            // `FUN_00491e30` case 0x2a (`0x4921a7`) stores the subject thing's
            // id (`thing+0x4`) with `params[0]`, the marker type, and clears
            // the slot holding the subject when that byte is zero. An action
            // point is a thing, so its own chain marks the point itself. The
            // player walk `FUN_004be6b0` case 0x2a (`0x4bea8d`) fills the
            // first free slot with the word at the player's own `+4`, its id,
            // and type zero, ignoring the record; every level-chain record
            // therefore points at the human Keeper's dungeon heart. The
            // retail table stores the runtime thing id; the port keys the
            // mark by the thing it stands for and keeps the type byte beside
            // it. A repeating trigger would add the same player slot again
            // every time it fires, so the port keeps one mark per subject.
            42 => {
                let (subject, add_only) = match (subject, ap) {
                    (Some(subject), _) => (subject, false),
                    (None, Some(id)) => (Subject::ActionPoint(id), false),
                    (None, None) => (Subject::Player(self.keeper_id()), true),
                };
                let Some(name) = self.objective_subject_name(subject) else {
                    return;
                };
                if !add_only && node.param_u8(0) == 0 {
                    if let Some(index) = self
                        .script_state
                        .objective_marks
                        .iter()
                        .position(|(marked, _)| *marked == subject)
                    {
                        self.script_state.objective_marks.remove(index);
                        self.log(format!("A {name} is no longer an objective."));
                    }
                } else if !self
                    .script_state
                    .objective_marks
                    .iter()
                    .any(|(marked, _)| *marked == subject)
                    && self.script_state.objective_marks.len() < 6
                {
                    let kind = if add_only { 0 } else { node.param_u8(0) };
                    self.script_state.objective_marks.push((subject, kind));
                    self.log(format!("A {name} is marked as an objective."));
                }
            }
            other => self.note_ignored(other),
        }
    }

    /// The noun a Make Objective log line calls one marked subject.
    fn objective_subject_name(&self, subject: Subject) -> Option<&'static str> {
        match subject {
            Subject::Creature(id) => self
                .creatures
                .iter()
                .find(|creature| creature.id == id)
                .map(|creature| creature.kind.name()),
            Subject::Hero(id) => self
                .heroes
                .iter()
                .find(|hero| hero.id == id)
                .map(|hero| hero.kind.name()),
            Subject::ActionPoint(id) => self
                .script
                .as_ref()
                .and_then(|script| script.action_point(id))
                .map(|_| "action point"),
            Subject::Player(id) => (id == self.keeper_id()
                || self.rivals.iter().any(|rival| rival.id == id))
            .then_some("dungeon heart"),
        }
    }

    /// Drop objective marks whose thing has left the realm, the way the
    /// original clears the slot when a thing is removed (`0x4808f1`).
    fn prune_objective_marks(&mut self) {
        let creatures = &self.creatures;
        let heroes = &self.heroes;
        let rivals = &self.rivals;
        let keeper = self.keeper_id();
        let script = self.script.as_ref();
        self.script_state
            .objective_marks
            .retain(|(subject, _)| match subject {
                Subject::Creature(id) => creatures.iter().any(|creature| creature.id == *id),
                Subject::Hero(id) => heroes.iter().any(|hero| hero.id == *id),
                Subject::ActionPoint(id) => script
                    .and_then(|script| script.action_point(*id))
                    .is_some(),
                Subject::Player(id) => {
                    *id == keeper || rivals.iter().any(|rival| rival.id == *id)
                }
            });
    }

    /// Record an action kind the core cannot perform.
    fn note_ignored(&mut self, kind: u8) {
        if self.script_state.ignored.len() < 64 && !self.script_state.ignored.contains(&kind) {
            self.script_state.ignored.push(kind);
        }
    }

    /// Set one of the level's three script toggles from an action's first
    /// parameter.
    fn set_toggle(&mut self, bit: u8, on: u8) {
        let mask = 1u8 << bit;
        if on == 1 {
            self.script_state.toggles |= mask;
        } else {
            self.script_state.toggles &= !mask;
        }
    }

    /// Give the room standing on `(x, y)` to `player`, the way action 49 does.
    ///
    /// The original changes the Room object the tile belongs to. The core has
    /// no room entities, so it walks the contiguous tiles of the same room
    /// kind; two same-kind rooms sharing an edge would be treated as one.
    fn change_room_owner(&mut self, x: i32, y: i32, player: u8) {
        let Some(room) = self.grid.get(x, y).and_then(Tile::room) else {
            return;
        };
        let owner = if player == 2 { 0 } else { player };
        let tile = room.tile();
        let mut stack = vec![(x, y)];
        let mut seen = std::collections::BTreeSet::new();
        while let Some((x, y)) = stack.pop() {
            if !seen.insert((x, y)) || self.grid.get(x, y) != Some(tile) {
                continue;
            }
            self.grid.set_owner(x, y, owner);
            stack.extend([(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]);
        }
        self.log(format!(
            "The script gives the {} at ({}, {}) to player {player}.",
            room.name(),
            x + 1,
            y + 1
        ));
    }

    /// Members of one party the original counts as incapacitated: the
    /// authored roster minus the members still in play. Party ids are the
    /// authored ones, zero included: realms 13, 14 and 17 query party 0 and
    /// all three author a roster for it, so it is an ordinary party. A party
    /// with no authored roster falls back to the fates the simulation
    /// recorded.
    ///
    /// A member a `Turncoat` spell converted still counts: the original's
    /// converted creature keeps its party byte, so it is in the level's thing
    /// list even after it changes sides.
    fn party_incapacitated(&self, party: u8) -> u32 {
        let Some(script) = self.script.as_ref() else {
            return self.script_state.party_casualties(party);
        };
        let Some(members) = script.parties.get(&party) else {
            return self.script_state.party_casualties(party);
        };
        let converted = self.script_state.party_turncoats.get(&party);
        let live = self
            .script_state
            .party_members
            .get(&party)
            .map(|ids| {
                ids.iter()
                    .filter(|id| {
                        self.heroes.iter().any(|hero| hero.id == **id)
                            || converted
                                .map(|ids| ids.contains(*id))
                                .unwrap_or(false)
                    })
                    .count()
            })
            .unwrap_or(0) as u32;
        (members.len() as u32).saturating_sub(live)
    }

    fn spawn_party(&mut self, node: ScriptNode) {
        let party_id = node.param_u8(0).wrapping_add(1);
        if self.script_state.parties_spawned.contains(&party_id) {
            return;
        }
        let members = self
            .script
            .as_ref()
            .and_then(|script| script.party(party_id))
            .cloned()
            .unwrap_or_default();
        if members.is_empty() {
            return;
        }
        self.script_state.parties_spawned.push(party_id);
        let anchor = {
            let script = self.script.as_ref();
            script
                .map(|script| script.action_point_centre(node.param_u8(4), self.heart_at))
                .unwrap_or(self.heart_at)
        };
        let in_place = node.param_u8(1) == 1;
        for member in members {
            let at = if in_place { member.at } else { anchor };
            let at = self.free_spot(at);
            let id = self.next_id;
            self.next_id += 1;
            self.script_state
                .party_members
                .entry(party_id)
                .or_default()
                .push(id);
            // Neither health nor damage depends on level: the per-level health
            // percentage (`settings + 0xe1`) and damage percentage (`+0x129`)
            // are initialised to 100 and only trigger action 65 writes the
            // grid, which no shipped map uses.
            let max_hp = (member.kind.base_hp() * self.difficulty.hero_hp_percent() / 100).max(1);
            let damage =
                (member.kind.damage() * self.difficulty.hero_damage_percent() / 100).max(1);
            let hp = (max_hp * member.health_percent.min(100) as i32 / 100).clamp(1, max_hp);
            let mut brain = crate::MessageBrain::default();
            brain.party_id = party_id;
            brain.set_flags_462_bit(2, true);
            self.heroes.push(Hero {
                id,
                kind: member.kind,
                level: member.level.clamp(1, MAX_LEVEL),
                at,
                facing: (0, -1),
                action_id: 0,
                action_bits: 0,
                action_timer: 0,
                action_flags: 0,
                action_target: (0, 0),
                hp,
                max_hp,
                boss: member.boss,
                damage,
                bounty: member.kind.bounty().saturating_add(member.gold),
                cooldown: 0,
                move_cooldown: 0,
                enraged: 0,
                poison: 0,
                frozen: 0,
                fear: 0,
                panic: 0,
                slow: 0,
                sleep: 0,
                chicken_timer: 0,
                chicken_original: None,
                turncoat_timer: 0,
                turncoat_player: 0,
                armour_timer: 0,
                invulnerable_timer: 0,
                on_fire_counter: 0,
                on_fire_player: 0,

                lightning_timer: 0,
                purse: 0,
                casino_big_winner_game_tick_remaining: 0,
                casino_big_winner_winnings: 0,
                brain,
                movement_mode: 0,
                prison_owner: 0,
                combat_pit_fighter: false,
            });
            self.hero_species.insert(id, member.species);
            if member.trigger != 0 {
                self.hero_trees.insert(id, member.trigger);
            }
        }
        self.log(format!("Hero party {party_id} enters the realm."));
    }

    fn set_objective(&mut self, node: ScriptNode) {
        let kind = self
            .script
            .as_ref()
            .and_then(|script| script.creature_kind(node.param_u8(0)));
        let target = {
            let script = self.script.as_ref();
            script
                .map(|script| script.action_point_centre(node.param_u8(4), self.heart_at))
                .unwrap_or(self.heart_at)
        };
        let mut moved = 0;
        for creature in &mut self.creatures {
            if kind.map(|kind| creature.kind == kind).unwrap_or(true) {
                creature.objective = Some(target);
                creature.job = crate::Job::Idle;
                moved += 1;
            }
        }
        if moved > 0 {
            self.log(format!(
                "{moved} creatures are ordered to ({}, {}).",
                target.0, target.1
            ));
        }
    }

    /// Move one creature toward its scripted objective.
    pub(crate) fn step_objective(
        &self,
        creature: &mut Creature,
        grid: &mut crate::Grid,
        doors: &[crate::Door],
    ) {
        let Some(target) = creature.objective else {
            return;
        };
        if creature.at == target {
            creature.objective = None;
            return;
        }
        if creature.move_cooldown == 0 {
            if let Some(step) =
                crate::path_step_for(grid, doors, self.keeper_id(), creature.at, target)
            {
                crate::face_step(creature, grid, step);
                creature.move_cooldown = creature.kind.move_cooldown();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Difficulty, LevelCurves};

    fn node(id: u16, tag: u32, kind: u8, child: u16, params: [u8; 8]) -> ScriptNode {
        ScriptNode {
            id,
            next: 0,
            child,
            repeats: 1,
            tag,
            kind,
            params,
        }
    }

    fn world() -> World {
        World::start_with(1, 0, Difficulty::Normal)
    }

    #[test]
    fn the_player_slap_count_is_a_running_number() {
        let mut world = world();
        let slap_node = |comparison: u8, player: u8, value: u32| ScriptNode {
            id: 1,
            next: 0,
            child: 0,
            repeats: 1,
            tag: CONDITION,
            kind: 71,
            params: [
                comparison,
                player,
                1,
                0,
                value as u8,
                (value >> 8) as u8,
                (value >> 16) as u8,
                (value >> 24) as u8,
            ],
        };
        assert!(
            !world.script_holds(&slap_node(5, 0, 2)),
            "nobody has been slapped yet"
        );
        world.script_state.slaps = 2;
        assert!(!world.script_holds(&slap_node(5, 0, 11)));
        assert!(world.script_holds(&slap_node(2, 0, 2)), "at most two slaps");
        assert!(world.script_holds(&slap_node(3, 0, 2)), "exactly two slaps");
        assert!(
            !world.script_holds(&slap_node(3, 1, 2)),
            "a record addressed at another keeper is not this player's count"
        );
    }

    #[test]
    fn rooms_of_one_kind_are_counted_one_by_one() {
        let mut world = world();
        // Two 3x3 libraries with rock between them. The grid only stores the
        // room tile, so connectivity is what tells them apart. A 3x3 room
        // has its centre interior gate tile and one book there, so each
        // room's furniture is its one object plus one.
        for (x0, y0) in [(6, 6), (12, 6)] {
            for y in y0..y0 + 3 {
                for x in x0..x0 + 3 {
                    world.grid.set(x, y, crate::Tile::Library);
                }
            }
        }
        assert_eq!(
            world.room_count(crate::RoomKind::Library),
            18,
            "room_count is still an area, in tiles"
        );
        assert_eq!(world.rooms().len(), 2, "rock between them makes two rooms");
        // Condition 25 counts rooms, and the kind byte filters by Rooms.kwd.
        // A zero kind keeps every room, the level's heart included.
        assert!(world.script_holds(&node(1, CONDITION, 25, 0, [3, 0, 0, 0, 3, 0, 0, 0])));
        let library = crate::RoomKind::Library.kwd_index();
        assert!(world.script_holds(&node(2, CONDITION, 25, 0, [3, library, 0, 0, 2, 0, 0, 0])));
        let lair = crate::RoomKind::Lair.kwd_index();
        assert!(
            !world.script_holds(&node(3, CONDITION, 25, 0, [5, lair, 0, 0, 1, 0, 0, 0])),
            "no lair has been built"
        );
        // Condition 26 is the biggest single room, not the kind's total.
        assert!(world.script_holds(&node(4, CONDITION, 26, 0, [3, library, 0, 0, 9, 0, 0, 0])));
        assert!(!world.script_holds(&node(5, CONDITION, 26, 0, [3, library, 0, 0, 8, 0, 0, 0])));
        assert!(
            !world.script_holds(&node(8, CONDITION, 26, 0, [5, lair, 0, 0, 1, 0, 0, 0])),
            "the kind byte filters the largest room too"
        );
        // Condition 68 sums each room's furniture: (1 + 1) twice.
        assert_eq!(world.room_furniture(crate::RoomKind::Library), 4);
        assert!(world.script_holds(&node(6, CONDITION, 68, 0, [3, library, 0, 0, 4, 0, 0, 0])));
        assert!(!world.script_holds(&node(7, CONDITION, 68, 0, [3, library, 0, 0, 5, 0, 0, 0])));
    }

    #[test]
    fn the_heart_and_a_claimed_portal_are_rooms() {
        let mut world = world();
        let keeper = world.keeper_id();
        let heart_tiles = world
            .room_list()
            .iter()
            .find(|(record, _)| *record == 5)
            .map(|(_, tiles)| tiles.len() as u32)
            .expect("the level's heart is a room");
        assert!(heart_tiles > 0);

        // Level 1's script asks for no heart room and levels 2, 3 and 8 ask
        // for a portal room, so both kinds are in the player's list.
        assert!(world.script_holds(&node(1, CONDITION, 25, 0, [3, 5, 1, 0, 1, 0, 0, 0])));
        assert!(!world.script_holds(&node(2, CONDITION, 25, 0, [3, 5, 1, 0, 0, 0, 0, 0])));
        assert!(world.script_holds(&node(
            3,
            CONDITION,
            26,
            0,
            [3, 5, 1, 0, heart_tiles as u8, 0, 0, 0]
        )));

        // A portal is a room only once the player has claimed it.
        for (x, y) in [(3, 3), (4, 3), (5, 3)] {
            world.grid.set(x, y, crate::Tile::Portal);
        }
        assert!(
            world.script_holds(&node(4, CONDITION, 25, 0, [3, 3, 1, 0, 0, 0, 0, 0])),
            "an unclaimed portal is nobody's"
        );
        for (x, y) in [(3, 3), (4, 3), (5, 3)] {
            world.grid.set(x, y, crate::Tile::ClaimedPortal);
            world.grid.set_owner(x, y, keeper);
        }
        assert!(world.script_holds(&node(5, CONDITION, 25, 0, [3, 3, 1, 0, 1, 0, 0, 0])));
        assert!(world.script_holds(&node(6, CONDITION, 26, 0, [3, 3, 1, 0, 3, 0, 0, 0])));
        // `FUN_004d8fc0` stores zero furniture for the Portal and the room's
        // tiles for the Heart.
        assert!(world.script_holds(&node(7, CONDITION, 68, 0, [3, 3, 1, 0, 0, 0, 0, 0])));
        assert!(world.script_holds(&node(
            8,
            CONDITION,
            68,
            0,
            [3, 5, 1, 0, heart_tiles as u8, 0, 0, 0]
        )));
    }

    #[test]
    fn the_room_list_is_the_players_own() {
        let mut world = world();
        let keeper = world.keeper_id();
        let treasury = crate::RoomKind::Treasury.kwd_index();
        let count = |comparison: u8, value: u32| {
            node(
                1,
                CONDITION,
                25,
                0,
                [
                    comparison,
                    treasury,
                    1,
                    0,
                    value as u8,
                    (value >> 8) as u8,
                    0,
                    0,
                ],
            )
        };
        world.grid.set(6, 6, crate::Tile::Treasury);
        assert!(
            !world.script_holds(&count(3, 0)),
            "a tile with no recorded owner is the player's"
        );
        // The Good Player's authored room is owner 1 and the Neutral Player's
        // is owner 2: level 3 ships a Good treasury and level 8 a neutral one,
        // and neither is the human Keeper's.
        world.grid.set_owner(6, 6, 1);
        assert!(world.script_holds(&count(3, 0)));
        world.grid.set_owner(6, 6, 2);
        assert!(world.script_holds(&count(3, 0)));
        world.grid.set_owner(6, 6, keeper);
        assert!(!world.script_holds(&count(3, 0)));
        assert!(world.script_holds(&count(5, 1)));

        // Condition 24 counts the player's room slabs of the named kind, not
        // every room tile on the level.
        world.grid.set(8, 6, crate::Tile::Treasury);
        world.grid.set_owner(8, 6, keeper);
        assert!(world.script_holds(&node(2, CONDITION, 24, 0, [3, treasury, 1, 0, 2, 0, 0, 0])));
        let heart = world
            .room_list()
            .iter()
            .find(|(record, _)| *record == 5)
            .map(|(_, tiles)| tiles.len() as u32)
            .unwrap_or(0);
        let all = heart + 2;
        assert!(world.script_holds(&node(
            3,
            CONDITION,
            24,
            0,
            [3, 0, 1, 0, all as u8, (all >> 8) as u8, 0, 0]
        )));
    }

    #[test]
    fn touching_rooms_of_one_kind_merge() {
        let mut world = world();
        for y in 6..9 {
            for x in 6..9 {
                world.grid.set(x, y, crate::Tile::Library);
            }
        }
        assert_eq!(world.rooms().len(), 1, "no gap means one room");
        // One interior book object plus the room's own one.
        assert_eq!(world.room_furniture(crate::RoomKind::Library), 2);
    }

    #[test]
    fn a_terrain_action_writes_one_tile() {
        let mut world = world();
        // Alter Terrain: terrain 2 (rock), player 3, then x = 6, y = 20.
        world.script_perform(node(1, ACTION, 22, 0, [2, 3, 0, 0, 6, 0, 20, 0]));
        assert_eq!(world.grid.get(6, 20), Some(crate::Tile::Rock));
        assert!(
            !world.script_state.ignored.contains(&22),
            "the action is performed, not recorded as ignored"
        );
        // Terrain 8 is claimed path, so the same tile is rewritten.
        world.script_perform(node(2, ACTION, 22, 0, [8, 3, 0, 0, 6, 0, 20, 0]));
        assert_eq!(world.grid.get(6, 20), Some(crate::Tile::Floor));
        // The coordinates are 1-based in the file and one tile wide: the tile
        // next door is untouched.
        assert_ne!(world.grid.get(7, 20), Some(crate::Tile::Floor));
    }

    /// Action 37 writes only the player's portal flag (`DKII.exe`
    /// `FUN_004be6b0` case 0x25); it must not rewrite portal tiles.
    #[test]
    fn the_portal_status_action_sets_a_flag_and_leaves_the_map_alone() {
        let mut world = world();
        world.grid.set(3, 3, crate::Tile::Portal);
        world.grid.set(4, 3, crate::Tile::ClaimedPortal);
        world.script_perform(node(1, ACTION, 37, 0, [1, 0, 0, 0, 0, 0, 0, 0]));
        assert!(world.script_state.portal_status);
        assert_eq!(world.grid.get(3, 3), Some(crate::Tile::Portal));
        assert_eq!(world.grid.get(4, 3), Some(crate::Tile::ClaimedPortal));
        world.script_perform(node(2, ACTION, 37, 0, [0, 0, 0, 0, 0, 0, 0, 0]));
        assert!(!world.script_state.portal_status);
        assert_eq!(world.grid.get(3, 3), Some(crate::Tile::Portal));
    }

    /// Action 34 (`Set Music Level`) is a no-op in this build: the handler
    /// calls the game's `+0x264` vtable slot (`0x4fd680`), which only returns
    /// the current-player word at `+0x62c3`, ignores that result and reads no
    /// parameter. The core records it as ignored rather than inventing a
    /// music level.
    #[test]
    fn the_music_level_action_is_a_recorded_no_op() {
        let mut world = world();
        world.script_perform(node(1, ACTION, 34, 0, [6, 0, 0, 0, 0, 0, 0, 0]));
        assert!(world.script_state.ignored.contains(&34));
    }

    /// Action 2 places `Objects.kwd` 28 (Portal Gem) for the player it names.
    /// All five shipped records use the same eight-byte shape.
    #[test]
    fn the_create_portal_gem_action_places_a_loose_gem() {
        let mut world = world();
        world.script_perform(node(1, ACTION, 2, 0, [28, 1, 0, 0, 6, 0, 20, 0]));
        assert_eq!(
            world.portal_gems,
            vec![crate::PortalGem {
                at: (6, 20),
                owner: 1,
            }]
        );
        assert!(
            !world.script_state.ignored.contains(&2),
            "the action is performed, not recorded as ignored"
        );
    }

    /// Only the shipped object, a real player and a tile on the map are
    /// accepted; anything else is recorded rather than guessed.
    #[test]
    fn a_create_portal_gem_action_off_the_map_is_ignored() {
        let mut off_map = world();
        off_map.script_perform(node(
            1,
            ACTION,
            2,
            0,
            [28, 1, 0, 0, (off_map.grid.width() as u16).to_le_bytes()[0],
                (off_map.grid.width() as u16).to_le_bytes()[1], 20, 0],
        ));
        assert!(off_map.portal_gems.is_empty());
        assert!(off_map.script_state.ignored.contains(&2));

        let mut wrong_object = world();
        wrong_object.script_perform(node(1, ACTION, 2, 0, [27, 1, 0, 0, 6, 0, 20, 0]));
        assert!(
            wrong_object.portal_gems.is_empty(),
            "27 is not the shipped Gem"
        );

        let mut wrong_player = world();
        wrong_player.script_perform(node(1, ACTION, 2, 0, [28, 0, 0, 0, 6, 0, 20, 0]));
        assert!(
            wrong_player.portal_gems.is_empty(),
            "player 0 owns no dungeon"
        );
    }

    /// Action 30 stores the authored seconds as a countdown, and the step
    /// spends one tick of it; it is no longer an ignored action.
    #[test]
    fn the_health_flower_action_runs_for_its_authored_seconds() {
        let mut world = world();
        world.script_perform(node(1, ACTION, 30, 0, [60, 0, 0, 0, 0, 0, 0, 0]));
        assert_eq!(
            world.script_state.health_flower,
            60 * crate::TICKS_PER_SECOND,
            "the shipped tutorial asks for sixty seconds"
        );
        assert!(
            world.health_flowers_visible(),
            "the flowers are shown while the count runs"
        );
        assert!(
            !world.script_state.ignored.contains(&30),
            "the action is performed, not recorded as ignored"
        );
        world.step();
        assert_eq!(
            world.script_state.health_flower,
            60 * crate::TICKS_PER_SECOND - 1
        );
        world.script_state.health_flower = 1;
        world.step();
        assert!(!world.health_flowers_visible(), "the display expires");
    }

    /// Action 18 is symmetric, allies on mode zero and breaks the alliance on
    /// any other mode, as the shipped handler does.
    #[test]
    fn the_set_alliance_action_allies_and_breaks_in_both_directions() {
        let mut world = world();
        world.script_perform(node(1, ACTION, 18, 0, [7, 5, 0, 0, 0, 0, 0, 0]));
        assert_eq!(world.script_state.alliances, vec![(5, 7)]);
        assert!(world.script_state.allied(5, 7));
        assert!(world.script_state.allied(7, 5), "the pair is symmetric");
        assert!(!world.script_state.allied(5, 6));
        assert!(
            !world.script_state.ignored.contains(&18),
            "the action is performed, not recorded as ignored"
        );

        // A second add does not duplicate the pair.
        world.script_perform(node(2, ACTION, 18, 0, [5, 7, 0, 0, 0, 0, 0, 0]));
        assert_eq!(world.script_state.alliances, vec![(5, 7)]);

        // Mode 1 dissolves it; the realm 11 record `7,5,1` does exactly this.
        world.script_perform(node(3, ACTION, 18, 0, [7, 5, 1, 0, 0, 0, 0, 0]));
        assert!(world.script_state.alliances.is_empty());
        assert!(!world.script_state.allied(5, 7));

        // A player paired with itself changes nothing.
        world.script_perform(node(4, ACTION, 18, 0, [4, 4, 0, 0, 0, 0, 0, 0]));
        assert!(world.script_state.alliances.is_empty());
    }

    /// Action 42 marks the thing whose tree fired it in one of six slots and
    /// clears that slot when its first parameter is zero.
    #[test]
    fn a_creature_tree_marks_and_clears_an_objective() {
        let mut world = world();
        let mut script = Script::new();
        script.add(node(10, CONDITION, 19, 11, [5, 0, 0, 0, 0, 0, 0, 0]));
        script.add(node(11, ACTION, 42, 0, [1, 0, 0, 0, 0, 0, 0, 0]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let marked = world.spawn_creature_at(CreatureKind::Goblin, (6, 6), 1);
        let other = world.spawn_creature_at(CreatureKind::Goblin, (7, 6), 1);
        for creature in &mut world.creatures {
            if creature.id == marked {
                creature.trigger = 10;
            }
        }
        world.run_script();
        assert_eq!(
            world.objective_marks(),
            &[(Subject::Creature(marked), 1)],
            "the tree marks its own creature and nothing else"
        );
        assert_eq!(world.objective_kind(Subject::Creature(marked)), Some(1));
        assert_eq!(world.objective_kind(Subject::Creature(other)), None);
        assert!(
            !world.script_state.ignored.contains(&42),
            "the thing form is performed, not recorded as ignored"
        );

        // The save keeps the marks and the type byte beside them.
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.objective_marks(), world.objective_marks());

        // A zero first parameter clears the slot holding this thing.
        world.script_perform_for(
            node(12, ACTION, 42, 0, [0; 8]),
            Some(Subject::Creature(marked)),
            None,
        );
        assert!(world.objective_marks().is_empty());

        // Six slots: later marks are dropped once the table is full. A
        // repeating trigger that names the same thing again keeps its single
        // mark instead of filling the table with copies of it.
        world.script_state.objective_marks.clear();
        for _ in 0..3 {
            world.script_perform_for(
                node(13, ACTION, 42, 0, [1, 0, 0, 0, 0, 0, 0, 0]),
                Some(Subject::Creature(marked)),
                None,
            );
        }
        assert_eq!(world.objective_marks().len(), 1);
        let mut six = Vec::new();
        for i in 0..7i32 {
            six.push(world.spawn_creature_at(CreatureKind::Goblin, (8 + i, 6), 1));
        }
        for id in &six {
            world.script_perform_for(
                node(13, ACTION, 42, 0, [1, 0, 0, 0, 0, 0, 0, 0]),
                Some(Subject::Creature(*id)),
                None,
            );
        }
        assert_eq!(world.objective_marks().len(), 6);
        assert_eq!(
            world.objective_kind(Subject::Creature(six[6])),
            None,
            "the seventh subject finds the table full"
        );

        // The player walk ignores the record and stores the player's own id
        // with type zero: the human Keeper's dungeon heart.
        world.script_state.objective_marks.clear();
        world.script_perform(node(14, ACTION, 42, 0, [3, 0, 26, 0, 0, 0, 0, 0]));
        assert_eq!(world.objective_marks(), &[(Subject::Player(3), 0)]);
        assert!(
            !world.script_state.ignored.contains(&42),
            "the player form is performed too"
        );
    }

    /// An action point is a thing, so its own chain's Make Objective marks
    /// the point itself and a zero parameter clears that mark again.
    #[test]
    fn an_action_point_marks_itself_as_an_objective() {
        let mut world = world();
        let mut script = Script::new();
        script.action_points.insert(7, ((2, 2), (4, 4)));
        world.install_script(script);
        world.script_perform_for(
            node(1, ACTION, 42, 0, [3, 0, 0, 0, 0, 0, 0, 0]),
            None,
            Some(7),
        );
        assert_eq!(world.objective_marks(), &[(Subject::ActionPoint(7), 3)]);
        assert_eq!(world.script_action_point(7), Some(((2, 2), (4, 4))));

        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.objective_marks(), world.objective_marks());

        world.script_perform_for(node(2, ACTION, 42, 0, [0; 8]), None, Some(7));
        assert!(world.objective_marks().is_empty());
    }

    #[test]
    fn the_widescreen_action_switches_the_cinematic_view() {
        let mut world = world();
        assert!(!world.widescreen());
        world.script_perform(node(1, ACTION, 38, 0, [1, 0, 0, 0, 0, 0, 0, 0]));
        assert!(world.widescreen());
        assert!(
            !world.script_state.ignored.contains(&38),
            "the action is performed, not recorded as ignored"
        );

        // The flag survives a save and load.
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert!(loaded.widescreen());

        // A first parameter other than one switches the view back off.
        world.script_perform(node(2, ACTION, 38, 0, [0; 8]));
        assert!(!world.widescreen());
        world.script_perform(node(3, ACTION, 38, 0, [2, 0, 0, 0, 0, 0, 0, 0]));
        assert!(!world.widescreen(), "only one means on");
    }

    #[test]
    fn the_slaps_limit_action_sets_a_ceiling() {
        let mut world = world();
        assert_eq!(world.slap_limit(), u32::MAX);
        assert_eq!(world.slaps_left(), None, "no limit means no count");
        world.script_perform(node(1, ACTION, 50, 0, [0, 3, 0, 0, 0, 0, 0, 0]));
        assert_eq!(world.slap_limit(), 3);
        assert_eq!(world.slaps_left(), Some(3));
        assert!(
            !world.script_state.ignored.contains(&50),
            "the action is performed, not recorded as ignored"
        );

        // Each slap spends one, and the count stops at zero.
        world.script_state.slaps = 1;
        assert_eq!(world.slaps_left(), Some(2));
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(loaded.slap_limit(), 3);
        assert_eq!(loaded.slaps_left(), Some(2));
        world.script_state.slaps = 5;
        assert_eq!(world.slaps_left(), Some(0));
    }

    #[test]
    fn a_creature_trees_health_condition_reads_its_own_creature() {
        let mut world = world();
        // "Creature Health <= 50 %" removes the thing whose tree fired.
        let mut script = Script::new();
        script.add(node(10, CONDITION, 36, 11, [2, 0, 0, 0, 50, 0, 0, 0]));
        script.add(node(11, ACTION, 35, 0, [0; 8]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let wounded = world.spawn_creature_at(CreatureKind::Goblin, (6, 6), 1);
        let healthy = world.spawn_creature_at(CreatureKind::Goblin, (7, 6), 1);
        for creature in &mut world.creatures {
            if creature.id == wounded || creature.id == healthy {
                creature.trigger = 10;
            }
            if creature.id == wounded {
                creature.hp = (creature.max_hp() / 2).max(1);
            }
        }
        world.run_script();
        assert!(
            !world.creatures.iter().any(|creature| creature.id == wounded),
            "the wounded creature's own tree holds"
        );
        assert!(
            world.creatures.iter().any(|creature| creature.id == healthy),
            "the healthy creature's tree does not"
        );
    }

    #[test]
    fn a_creature_tree_attaches_the_portal_gem() {
        let mut world = world();
        // "At least zero creatures" always holds, so its child fires at once.
        let mut script = Script::new();
        script.add(node(10, CONDITION, 19, 11, [5, 0, 0, 0, 0, 0, 0, 0]));
        script.add(node(11, ACTION, 20, 0, [0; 8]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let holder = world.spawn_creature_at(CreatureKind::Goblin, (6, 6), 1);
        let other = world.spawn_creature_at(CreatureKind::Goblin, (7, 6), 1);
        for creature in &mut world.creatures {
            if creature.id == holder {
                creature.trigger = 10;
            }
        }
        world.run_script();
        assert!(
            world.gem_carriers.contains(&Subject::Creature(holder)),
            "the tree gives its own creature the Gem"
        );
        assert!(
            !world.gem_carriers.contains(&Subject::Creature(other)),
            "a creature with no tree holds nothing"
        );
        assert!(!world.gem_claimed);
        let loaded = World::load_text(&world.save_text()).unwrap();
        assert_eq!(
            loaded.gem_carriers, world.gem_carriers,
            "the save keeps the holder"
        );
        for creature in &mut world.creatures {
            if creature.id == holder {
                creature.hp = 0;
            }
        }
        world.cleanup();
        assert!(world.gem_claimed, "the Gem falls with its holder");
        assert!(world.gem_carriers.is_empty());
    }

    #[test]
    fn a_removed_gem_holder_leaves_the_gem_behind() {
        let mut world = world();
        let mut script = Script::new();
        script.add(node(10, CONDITION, 19, 11, [5, 0, 0, 0, 0, 0, 0, 0]));
        let mut attach = node(11, ACTION, 20, 0, [0; 8]);
        attach.next = 12;
        script.add(attach);
        script.add(node(12, ACTION, 35, 0, [0; 8]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let holder = world.spawn_creature_at(CreatureKind::Goblin, (6, 6), 1);
        for creature in &mut world.creatures {
            if creature.id == holder {
                creature.trigger = 10;
            }
        }
        world.run_script();
        assert!(
            world.creatures.iter().all(|creature| creature.id != holder),
            "the tree takes its own creature off the map"
        );
        assert!(world.gem_carriers.is_empty(), "no stale holder is left");
        assert!(
            world.gem_claimed,
            "the Gem the holder carried stays in the realm"
        );
    }

    #[test]
    fn raising_a_creature_event_runs_its_nodes_children() {
        let mut world = world();
        let mut script = Script::new();
        // The creature's own tree: "when afraid, set flag 5".
        script.add(node(10, CONDITION, 12, 11, [0; 8]));
        script.add(node(11, ACTION, 7, 0, [5, 0x0A, 0, 0, 1, 0, 0, 0]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let id = world.spawn_creature_at(CreatureKind::Goblin, (9, 4), 1);
        for creature in &mut world.creatures {
            if creature.id == id {
                creature.trigger = 10;
            }
        }
        world.run_script();
        assert_eq!(
            world.script_state.flags[5], 0,
            "the event condition is not polled"
        );
        world.script_raise(Subject::Creature(id), 12);
        assert_eq!(
            world.script_state.flags[5], 1,
            "the raise runs the matching node's child chain"
        );
        world.run_script();
        assert_eq!(
            world.script_state.flags[5], 1,
            "the event leaves no pollable state behind"
        );
    }

    #[test]
    fn a_fear_trap_raises_kind_twelve_at_the_dread_sample() {
        let mut world = world();
        let mut script = Script::new();
        script.add(node(10, CONDITION, 12, 11, [0; 8]));
        script.add(node(11, ACTION, 7, 0, [5, 0x0A, 0, 0, 1, 0, 0, 0]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let id = world.spawn_creature_at(CreatureKind::Goblin, (9, 4), 1);
        let mut at = (9, 4);
        for creature in &mut world.creatures {
            if creature.id == id {
                creature.trigger = 10;
                at = creature.at;
            }
        }
        world.traps.push(crate::Trap {
            at,
            kind: crate::TrapKind::Fear,
            charges: 1,
            owner: 4,
            cooldown: 0,
            hp: (crate::TrapKind::Fear).hp(),
            repair_timer: 0,
            ambient_timer: (crate::TrapKind::Fear).ambient_period_ticks(),
            pulse: 0,
            pulse_timer: 0,
            trigger_target: None,
            disarmer: None,
        });
        world.step();
        assert_eq!(
            world.script_state.flags[5], 0,
            "shot 25 is a no-op, so firing raises nothing"
        );
        world.run_dread_broadcast();
        world.run_dread_source_flee();
        assert_eq!(
            world.script_state.creatures_afraid,
            1,
            "the sample fired"
        );
        assert_eq!(
            world.script_state.flags[5], 1,
            "the sample raises 12 on the thing it hit"
        );
    }

    #[test]
    fn a_dying_creature_raises_kind_sixteen_then_kind_four() {
        let mut world = world();
        let mut script = Script::new();
        // The root's sibling chain: "when dying, set flag 5" then "when
        // killed, set flag 6".
        let mut dying = node(10, CONDITION, 16, 11, [0; 8]);
        dying.next = 12;
        script.add(dying);
        script.add(node(11, ACTION, 7, 0, [5, 0x0A, 0, 0, 1, 0, 0, 0]));
        script.add(node(12, CONDITION, 4, 13, [0; 8]));
        script.add(node(13, ACTION, 7, 0, [6, 0x0A, 0, 0, 1, 0, 0, 0]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let id = world.spawn_creature_at(CreatureKind::Goblin, (9, 4), 1);
        for creature in &mut world.creatures {
            if creature.id == id {
                creature.trigger = 10;
                creature.hp = 0;
            }
        }
        world.step();
        assert_eq!(
            world.script_state.flags[5], 1,
            "zero health raises 16 on the dying creature's own tree"
        );
        assert_eq!(
            world.script_state.flags[6], 1,
            "the death also raises 4 after 16"
        );
    }

    #[test]
    fn a_slap_raises_kind_five_on_the_creatures_tree() {
        let mut world = world();
        let mut script = Script::new();
        script.add(node(10, CONDITION, 5, 11, [0; 8]));
        script.add(node(11, ACTION, 7, 0, [5, 0x0A, 0, 0, 1, 0, 0, 0]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let id = world.spawn_creature_at(CreatureKind::Goblin, (9, 4), 1);
        let mut at = (9, 4);
        for creature in &mut world.creatures {
            if creature.id == id {
                creature.trigger = 10;
                at = creature.at;
            }
        }
        world.slap(at.0, at.1).unwrap();
        assert_eq!(
            world.script_state.flags[5], 1,
            "a slap raises 5 on the creature it lands on"
        );
    }

    #[test]
    fn a_placed_creature_raises_kind_three_when_the_script_installs() {
        let mut world = world();
        let id = world.spawn_creature_at(CreatureKind::Goblin, (9, 4), 1);
        for creature in &mut world.creatures {
            if creature.id == id {
                creature.trigger = 10;
            }
        }
        let mut script = Script::new();
        script.add(node(10, CONDITION, 3, 11, [0; 8]));
        script.add(node(11, ACTION, 7, 0, [5, 0x0A, 0, 0, 1, 0, 0, 0]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        assert_eq!(
            world.script_state.flags[5], 1,
            "placing a scripted thing raises 3 once, as the map loads"
        );
    }

    #[test]
    fn a_raise_only_matches_the_named_kind_and_the_subjects_own_tree() {
        let mut world = world();
        let mut script = Script::new();
        script.add(node(10, CONDITION, 16, 11, [0; 8]));
        script.add(node(11, ACTION, 7, 0, [5, 0x0A, 0, 0, 1, 0, 0, 0]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let dying = world.spawn_creature_at(CreatureKind::Goblin, (9, 4), 1);
        let other = world.spawn_creature_at(CreatureKind::Goblin, (10, 4), 1);
        for creature in &mut world.creatures {
            if creature.id == dying {
                creature.trigger = 10;
            }
        }
        world.script_raise(Subject::Creature(other), 16);
        assert_eq!(
            world.script_state.flags[5], 0,
            "another creature's raise does not touch this tree"
        );
        world.script_raise(Subject::Creature(dying), 12);
        assert_eq!(
            world.script_state.flags[5], 0,
            "a different event kind does not run the node"
        );
        world.script_raise(Subject::Creature(dying), 16);
        assert_eq!(world.script_state.flags[5], 1);
    }

    #[test]
    fn a_creature_tree_zooms_to_its_own_creature() {
        let mut world = world();
        let mut script = Script::new();
        script.add(node(10, CONDITION, 19, 11, [5, 0, 0, 0, 0, 0, 0, 0]));
        script.add(node(11, ACTION, 43, 0, [0; 8]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let id = world.spawn_creature_at(CreatureKind::Goblin, (9, 4), 1);
        for creature in &mut world.creatures {
            if creature.id == id {
                creature.trigger = 10;
            }
        }
        world.run_script();
        let at = world
            .creatures
            .iter()
            .find(|creature| creature.id == id)
            .map(|creature| creature.at);
        assert_eq!(
            world.script_state.camera_target,
            at,
            "the viewport looks at the thing whose tree fired"
        );
        assert!(!world.script_state.ignored.contains(&43));
    }

    #[test]
    fn a_creature_tree_possesses_its_own_creature() {
        let mut world = world();
        let mut script = Script::new();
        script.add(node(10, CONDITION, 19, 11, [5, 0, 0, 0, 0, 0, 0, 0]));
        script.add(node(11, ACTION, 21, 0, [0; 8]));
        script.thing_triggers.insert(10);
        script.finish();
        world.install_script(script);
        let id = world.spawn_creature_at(CreatureKind::Goblin, (5, 7), 1);
        let other = world.spawn_creature_at(CreatureKind::Goblin, (6, 7), 1);
        for creature in &mut world.creatures {
            if creature.id == id {
                creature.trigger = 10;
            }
        }
        world.run_script();
        assert_eq!(world.possessed_creature(), Some(id));
        assert_ne!(world.possessed_creature(), Some(other));
        assert!(!world.script_state.ignored.contains(&21));
    }

    #[test]
    fn a_hero_tree_removes_its_own_hero() {
        let mut world = world();
        // "At least zero creatures" always holds, so its child fires at once.
        let mut script = Script::new();
        script.add(node(10, CONDITION, 19, 11, [5, 0, 0, 0, 0, 0, 0, 0]));
        script.add(node(11, ACTION, 35, 0, [0; 8]));
        script.thing_triggers.insert(10);
        script.parties.insert(
            1,
            vec![
                ScriptHero {
                    kind: HeroKind::Guard,
                    level: 1,
                    health_percent: 100,
                    at: (5, 5),
                    boss: false,
                    gold: 0,
                    trigger: 10,
                    species: 25,
                },
                ScriptHero {
                    kind: HeroKind::Guard,
                    level: 1,
                    health_percent: 100,
                    at: (6, 5),
                    boss: false,
                    gold: 0,
                    trigger: 0,
                    species: 25,
                },
            ],
        );
        script.finish();
        assert!(
            !script.roots.contains(&10),
            "a hero's tree is not one of the level's chains"
        );
        world.install_script(script);
        world.spawn_party(node(20, ACTION, 14, 0, [0, 1, 0, 0, 0, 0, 0, 0]));
        let ids: Vec<u32> = world.heroes.iter().map(|hero| hero.id).collect();
        assert_eq!(ids.len(), 2, "the party brings both members in");
        assert_eq!(world.hero_trees.get(&ids[0]), Some(&10));
        assert_eq!(
            world.hero_trees.get(&ids[1]),
            None,
            "a member with no authored tree runs none"
        );
        world.run_script();
        assert_eq!(
            world.heroes.len(),
            1,
            "the tree takes its own hero off the map"
        );
        assert_eq!(world.heroes[0].id, ids[1], "the other hero stays");
    }

    #[test]
    fn a_creature_tree_feeds_its_own_creature() {
        let mut world = world();
        // "At least zero creatures" always holds, so its child fires at once.
        let mut script = Script::new();
        script.add(node(10, CONDITION, 19, 11, [5, 0, 0, 0, 0, 0, 0, 0]));
        script.add(node(11, ACTION, 29, 0, [0; 8]));
        script.thing_triggers.insert(10);
        script.finish();
        assert!(
            !script.roots.contains(&10),
            "a creature's tree is not one of the level's chains"
        );
        world.install_script(script);
        let fed = world.spawn_creature_at(CreatureKind::Goblin, (6, 6), 1);
        let other = world.spawn_creature_at(CreatureKind::Goblin, (7, 6), 1);
        for creature in &mut world.creatures {
            creature.hunger = 0;
        }
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == fed)
            .unwrap();
        world.creatures[index].trigger = 10;
        world.run_script();
        assert!(CreatureKind::Goblin.hunger_step() > 0, "the Goblin eats");
        let hunger = |id: u32| {
            world
                .creatures
                .iter()
                .find(|creature| creature.id == id)
                .unwrap()
                .hunger
        };
        assert_eq!(
            hunger(fed),
            crate::HUNGER_LIMIT,
            "the creature's own tree makes it hungry"
        );
        assert_eq!(hunger(other), 0, "another creature's tree is not its own");
        assert!(!world.script_state.ignored.contains(&29));
    }

    #[test]
    fn a_create_creature_action_places_the_authored_creature() {
        let mut world = world();
        for y in 19..=23 {
            for x in 5..=7 {
                world.grid.set(x, y, crate::Tile::Floor);
            }
        }
        let mut script = Script::new();
        script.human_player = 3;
        script.creature_kinds[11] = Some(CreatureKind::Salamander);
        world.install_script(script);
        // Create Creature: [creature][player][level][flags][x][y].
        world.script_perform(node(1, ACTION, 1, 0, [11, 3, 2, 43, 6, 0, 20, 0]));
        let salamander = world
            .creatures
            .iter()
            .find(|creature| creature.kind == CreatureKind::Salamander)
            .expect("the Keeper's creature is created");
        assert_eq!(salamander.at, (6, 20), "the authored tile, not the heart");
        assert_eq!(salamander.level(), 2, "the authored experience level");
        assert_eq!(
            salamander.brain.flags_462, 0x29,
            "flags 43 sets +0x462 bits 0, 3 and 5 and clears 4, 6, 7"
        );
        assert_ne!(salamander.brain.flags_3e9 & (1 << 7), 0);
        assert_eq!(salamander.brain.flags_3e9 & (1 << 9), 0);
        // Flags 4 sets only +0x3e9 bit 9; the setters clear the constructor's
        // default bits 0 and 3 of +0x462. Bit 1 is not read.
        world.script_perform(node(4, ACTION, 1, 0, [11, 3, 1, 4, 6, 0, 23, 0]));
        let second = world
            .creatures
            .iter()
            .find(|creature| creature.at == (6, 23))
            .expect("the second creature is created");
        assert_eq!(second.brain.flags_462, 0);
        assert_eq!(second.brain.flags_3e9 & (1 << 7), 0);
        assert_ne!(second.brain.flags_3e9 & (1 << 9), 0);
        // The second parameter is the player, not the creature: a record for
        // another keeper is not the human's to receive.
        let count = world.creatures.len();
        world.script_perform(node(2, ACTION, 1, 0, [11, 5, 2, 43, 6, 0, 21, 0]));
        assert_eq!(world.creatures.len(), count, "another player's creature");
        // The first parameter names the creature in `Creatures.kwd`; record 2
        // is a hero, which has no Keeper creature kind.
        world.script_perform(node(3, ACTION, 1, 0, [2, 3, 1, 0, 6, 0, 22, 0]));
        assert_eq!(world.creatures.len(), count, "not a Keeper creature");
        assert!(
            !world.script_state.ignored.contains(&1),
            "the action is performed, not recorded as ignored"
        );
    }

    #[test]
    fn set_fight_flag_writes_the_subjects_bit_zero() {
        let mut world = world();
        let id = world.spawn_creature_at(CreatureKind::Goblin, (9, 4), 1);
        let flag = |world: &World| {
            world
                .creatures
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.brain.flags_462 & 1)
                .unwrap_or(1)
        };
        assert_ne!(flag(&world), 0);
        // Only params[0] == 1 sets; any other value clears.
        world.script_perform_for(
            node(1, ACTION, 36, 0, [0; 8]),
            Some(Subject::Creature(id)),
            None,
        );
        assert_eq!(flag(&world), 0);
        world.script_perform_for(
            node(2, ACTION, 36, 0, [2, 0, 0, 0, 0, 0, 0, 0]),
            Some(Subject::Creature(id)),
            None,
        );
        assert_eq!(flag(&world), 0);
        world.script_perform_for(
            node(3, ACTION, 36, 0, [1, 0, 0, 0, 0, 0, 0, 0]),
            Some(Subject::Creature(id)),
            None,
        );
        assert_ne!(flag(&world), 0);
        assert!(!world.script_state.ignored.contains(&36));
    }

    #[test]
    fn display_text_string_is_a_performed_no_op() {
        let mut world = world();
        world.script_perform(node(1, ACTION, 25, 0, [7, 0, 0, 0, 0, 0, 0, 0]));
        assert!(
            !world.script_state.ignored.contains(&25),
            "the original performer returns without touching state"
        );
    }

    #[test]
    fn generate_creature_reads_the_species_first() {
        let mut world = world();
        let mut script = Script::new();
        script.human_player = 1;
        script.creature_kinds[1] = Some(CreatureKind::Imp);
        script.creature_kinds[7] = Some(CreatureKind::Skeleton);
        world.install_script(script);
        // The starting imps would satisfy the "no Imp" check below.
        world.creatures.clear();
        // Generate Creature: [creature][level]. Record 7 is the species and
        // the second byte is the experience level, so no Imp may appear.
        world.script_perform(node(1, ACTION, 28, 0, [7, 3, 0, 0, 0, 0, 0, 0]));
        let skeleton = world
            .creatures
            .iter()
            .find(|creature| creature.kind == CreatureKind::Skeleton)
            .expect("the authored species is created");
        assert_eq!(
            skeleton.level(),
            3,
            "the second parameter levels the new creature"
        );
        assert!(
            !world
                .creatures
                .iter()
                .any(|creature| creature.kind == CreatureKind::Imp),
            "the player byte is not a creature record"
        );
        // Each node generates one creature: the level is not a player filter.
        let count = world.creatures.len();
        world.script_perform(node(2, ACTION, 28, 0, [7, 1, 0, 0, 0, 0, 0, 0]));
        assert_eq!(world.creatures.len(), count + 1, "one creature per node");
    }

    #[test]
    fn flashing_a_button_is_not_flashing_an_area() {
        let mut world = world();
        // Flash Button: [object kind][1-based record].
        world.script_perform(node(1, ACTION, 9, 0, [1, 2, 1, 0, 0, 0, 0, 0]));
        assert!(
            world.script_state.revealed.is_empty(),
            "a palette button has no area to outline"
        );
        assert_eq!(
            world.script_state.flashed_buttons,
            vec![(1, 2)],
            "the room button is the one to press"
        );
        // Flash Action Point: [action point].
        world.script_perform(node(2, ACTION, 16, 0, [21, 1, 0, 0, 0, 0, 0, 0]));
        assert_eq!(world.script_state.revealed, vec![21]);
    }

    #[test]
    fn a_true_condition_shows_its_objective_once() {
        let mut world = world();
        let mut script = Script::new();
        script.texts = vec!["Mine twelve thousand gold.".to_string()];
        // Flag 1 == 0, then Display Objective with text 0.
        script.add(node(1, CONDITION, 1, 2, [3, 1, 1, 0, 0, 0, 0, 0]));
        script.add(node(2, ACTION, 4, 0, [0, 0, 0, 0, 0, 0, 0, 0]));
        script.finish();
        world.install_script(script);
        world.step();
        assert_eq!(world.script_objective(), Some("Mine twelve thousand gold."));
        assert_eq!(world.objective(), "Mine twelve thousand gold.");
        let shown = world.script_state.objective.len();
        world.step();
        assert_eq!(
            world.script_state.objective.len(),
            shown,
            "repeats 1 must not fire twice"
        );
    }

    #[test]
    fn flag_and_timer_actions_change_state_and_text_resolves() {
        let mut world = world();
        let mut script = Script::new();
        script.texts = vec!["Keep digging.".to_string()];
        // Always true: set flag 2 = 7, start timer 5 at 42 seconds.
        script.add(node(1, CONDITION, 34, 2, [5, 0, 0, 0, 0, 0, 0, 0]));
        let mut flag = node(2, ACTION, 7, 0, [2, 0x0a, 0, 0, 7, 0, 0, 0]);
        flag.next = 3;
        script.add(flag);
        script.add(node(3, ACTION, 8, 0, [5, 0, 0, 0, 0, 0, 0, 0]));
        script.finish();
        world.tick = 42 * TICKS_PER_SECOND as u64;
        world.install_script(script);
        world.step();
        assert_eq!(world.script_state.flag(2), 7);
        assert_eq!(world.script_state.timer(5), 42);
        assert!(world.script_state.fired.contains_key(&1));
    }

    #[test]
    fn a_timer_condition_measures_seconds_since_it_started() {
        let mut world = world();
        world.tick = 17 * TICKS_PER_SECOND as u64;
        // Timer 3 started at 10 s: `>= 8` holds from 18 s on.
        world.script_state.timers[3] = 10;
        assert!(!world.script_holds(&node(1, CONDITION, 2, 0, [5, 3, 1, 0, 8, 0, 0, 0])));
        world.tick = 18 * TICKS_PER_SECOND as u64;
        assert!(world.script_holds(&node(2, CONDITION, 2, 0, [5, 3, 1, 0, 8, 0, 0, 0])));
        // A slot that never started is not running.
        assert!(!world.script_holds(&node(3, CONDITION, 2, 0, [5, 4, 1, 0, 0, 0, 0, 0])));
        // Bit 0 of byte 2 clear compares the slot with timer 6 instead.
        world.script_state.timers[6] = 12;
        assert!(!world.script_holds(&node(4, CONDITION, 2, 0, [4, 3, 0, 6, 0, 0, 0, 0])));
        assert!(world.script_holds(&node(5, CONDITION, 2, 0, [1, 3, 0, 6, 0, 0, 0, 0])));
        // Timer 0x10 is the time limit, which the secret levels ask for as 0.
        world.script_state.time_limit = None;
        assert!(world.script_holds(&node(6, CONDITION, 2, 0, [3, 16, 1, 0, 0, 0, 0, 0])));
        world.script_state.time_limit = Some(45);
        assert!(!world.script_holds(&node(7, CONDITION, 2, 0, [3, 16, 1, 0, 0, 0, 0, 0])));
        assert!(world.script_holds(&node(8, CONDITION, 2, 0, [5, 16, 1, 0, 30, 0, 0, 0])));
    }

    #[test]
    fn condition_72_follows_the_front_end_transition() {
        let mut world = world();
        // `[=][0][0][0][1]`: the transition has ended.
        let node = node(1, CONDITION, 72, 0, [3, 0, 0, 0, 1, 0, 0, 0]);
        assert!(
            world.script_holds(&node),
            "a headless level is already past the transition"
        );
        world.script_state.transition_ended = false;
        assert!(!world.script_holds(&node), "the briefing holds it back");
        world.script_state.transition_ended = true;
        assert!(world.script_holds(&node));
    }

    #[test]
    fn a_flag_condition_compares_the_level_score_or_another_flag() {
        let mut world = world();
        world.score = 100;
        // `[>=][128][1][0][100]`: id 128 is the level score.
        assert!(world.script_holds(&node(1, CONDITION, 1, 0, [5, 128, 1, 0, 100, 0, 0, 0])));
        assert!(!world.script_holds(&node(2, CONDITION, 1, 0, [4, 128, 1, 0, 100, 0, 0, 0])));
        // `[>][3][2][4][0]`: bit 0 of byte 2 clear compares flag 4.
        world.script_state.flags[3] = 5;
        world.script_state.flags[4] = 2;
        assert!(world.script_holds(&node(3, CONDITION, 1, 0, [4, 3, 2, 4, 0, 0, 0, 0])));
        world.script_state.flags[4] = 7;
        assert!(!world.script_holds(&node(4, CONDITION, 1, 0, [4, 3, 2, 4, 0, 0, 0, 0])));
    }

    #[test]
    fn flag_arithmetic_uses_the_shipped_operators() {
        let mut world = world();
        // 0x0A assign, 0x12 add, 0x0C assign another flag, 0x14 add another
        // flag: the four codes the campaign's `Flag` records use.
        let at = |world: &mut World, op: u8, value: u8| {
            world.script_perform(node(1, ACTION, 7, 0, [3, op, 0, 0, value, 0, 0, 0]));
        };
        at(&mut world, 0x0a, 10);
        assert_eq!(world.script_state.flag(3), 10);
        at(&mut world, 0x12, 6);
        assert_eq!(world.script_state.flag(3), 16);
        world.script_state.flags[4] = 9;
        at(&mut world, 0x0c, 4);
        assert_eq!(world.script_state.flag(3), 9);
        at(&mut world, 0x14, 3);
        assert_eq!(world.script_state.flag(3), 18, "adding itself doubles");
        // A flag is a byte and wraps; the engine keeps 128 of them.
        at(&mut world, 0x12, 250);
        assert_eq!(world.script_state.flag(3), 12);
        world.script_perform(node(2, ACTION, 7, 0, [120, 0x0a, 0, 0, 6, 0, 0, 0]));
        assert_eq!(world.script_state.flag(120), 6);
    }

    #[test]
    fn flag_128_is_the_level_score() {
        let mut world = world();
        // Scores start at zero for the campaign; the record assigns, adds
        // and subtracts `Level+0x6322` instead of a flag.
        world.script_perform(node(1, ACTION, 7, 0, [128, 0x0a, 0, 0, 250, 0, 0, 0]));
        assert_eq!(world.score, 250);
        world.script_perform(node(2, ACTION, 7, 0, [128, 0x12, 0, 0, 50, 0, 0, 0]));
        assert_eq!(world.score, 300);
        // No assign or add bit: the score subtracts, in full words.
        world.script_perform(node(3, ACTION, 7, 0, [128, 0x02, 0, 0, 100, 0, 0, 0]));
        assert_eq!(world.score, 200);
        assert_eq!(
            world.script_state.flag(128),
            0,
            "the level score is not flag 128"
        );
    }

    #[test]
    fn a_speech_uses_the_levels_own_line_and_bank() {
        let mut world = world();
        let mut script = Script::new();
        script.texts = vec!["Observe. Red flowers float above your imps.".to_string()];
        script.speeches = vec!["You have 5 minutes remaining".to_string()];
        script.speech_bank = Some(std::path::PathBuf::from("speech_level1HD.SDT"));
        // Level time >= 0: play speech 0.
        script.add(node(1, CONDITION, 34, 2, [5, 0, 0, 0, 0, 0, 0, 0]));
        script.add(node(2, ACTION, 24, 0, [0, 0, 0, 0, 0, 0, 0, 0]));
        script.finish();
        world.install_script(script);
        world.step();
        assert_eq!(world.script_state.speeches, vec![0]);
        assert!(
            world.log.iter().any(|line| line.contains("Red flowers")),
            "the level's line wins over the shared narrator table: {:?}",
            world.log
        );
    }

    #[test]
    fn a_trigger_spawns_the_party_it_names() {
        let mut world = world();
        let before = world.heroes.len();
        let mut script = Script::new();
        script.parties.insert(
            1,
            vec![ScriptHero {
                kind: HeroKind::Guard,
                level: 1,
                health_percent: 100,
                at: (1, 1),
                boss: false,
                gold: 250,
                trigger: 0,
                species: 25,
            }],
        );
        // Level time >= 0: create hero party 1 in place.
        script.add(node(1, CONDITION, 34, 2, [5, 0, 0, 0, 0, 0, 0, 0]));
        script.add(node(2, ACTION, 14, 0, [0, 1, 0, 0, 0, 0, 0, 0]));
        script.finish();
        world.install_script(script);
        world.step();
        assert_eq!(world.heroes.len(), before + 1);
        let spawned = world.heroes.last().unwrap();
        assert_eq!(spawned.kind, HeroKind::Guard);
        assert_eq!(
            spawned.bounty,
            HeroKind::Guard.bounty() + 250,
            "the member's authored purse joins the bounty"
        );
        assert_eq!(spawned.brain.party_id, 1);
        assert_ne!(spawned.brain.flags_462 & (1 << 2), 0);
        assert_eq!(world.script_state.parties_spawned, vec![1]);
    }

    #[test]
    fn a_make_action_opens_the_room_it_names() {
        let mut world = world();
        world.set_available_rooms(&[RoomKind::Lair]);
        let mut script = Script::new();
        // Level time >= 0: make Rooms.kwd record 6 (Library) available.
        script.add(node(1, CONDITION, 34, 2, [5, 0, 0, 0, 0, 0, 0, 0]));
        script.add(node(2, ACTION, 6, 0, [3, 1, 6, 1, 0, 0, 0, 0]));
        script.finish();
        world.install_script(script);
        world.step();
        assert!(world.room_available(RoomKind::Library));
        assert!(!world.room_available(RoomKind::Treasury));
    }

    #[test]
    fn a_make_action_reaches_every_class_the_realms_use() {
        let mut world = world();
        world.set_available_traps(&[TrapKind::Spike]);
        world.set_available_doors(&[DoorKind::Wooden]);
        world.set_available_spells(&[]);
        let mut script = Script::new();
        // Level time >= 0, then three sibling actions.
        script.add(node(1, CONDITION, 34, 2, [5, 0, 0, 0, 0, 0, 0, 0]));
        let action = |id: u16, next: u16, params: [u8; 8]| ScriptNode {
            id,
            next,
            child: 0,
            repeats: 1,
            tag: ACTION,
            kind: 6,
            params,
        };
        // Class 4 is the trap table: record 1 (gas) becomes available.
        script.add(action(2, 3, [3, 4, 1, 1, 0, 0, 0, 0]));
        // Class 3 is the door table: record 1 (wooden) is hidden again.
        script.add(action(3, 4, [3, 3, 1, 0, 0, 0, 0, 0]));
        // Class 5 is the spell table: record 6 (thunderbolt) is offered.
        script.add(action(4, 0, [3, 5, 6, 1, 0, 0, 0, 0]));
        script.finish();
        world.install_script(script);
        world.step();
        assert!(world.trap_available(TrapKind::Gas), "class 4 names traps");
        assert_eq!(
            world.available_traps,
            vec![TrapKind::Spike, TrapKind::Gas],
            "the added trap joins in palette order"
        );
        assert!(
            !world.door_available(DoorKind::Wooden),
            "class 3 names doors"
        );
        assert!(
            world.spell_available(Spell::Thunderbolt),
            "class 5 names spells"
        );
    }

    #[test]
    fn alter_speed_asks_for_normal_or_fast() {
        let mut world = world();
        assert_eq!(world.script_state.speed, None);
        world.script_perform(node(1, ACTION, 33, 0, [0, 0, 0, 0, 0, 0, 0, 0]));
        assert_eq!(world.script_state.speed, Some(0));
        world.script_perform(node(2, ACTION, 33, 0, [3, 0, 0, 0, 0, 0, 0, 0]));
        assert_eq!(
            world.script_state.speed,
            Some(1),
            "any nonzero parameter is the fast mode"
        );
    }

    #[test]
    fn the_three_level_toggles_are_bits_of_one_byte() {
        let mut world = world();
        assert!(world.script_state.creature_moods());
        assert!(world.script_state.messages_enabled());
        assert!(world.script_state.timer_speech());

        let mut script = Script::new();
        let action = |id: u16, kind: u8, next: u16, params: [u8; 8]| ScriptNode {
            id,
            next,
            child: 0,
            repeats: 1,
            tag: ACTION,
            kind,
            params,
        };
        script.add(node(1, CONDITION, 34, 2, [5, 0, 0, 0, 0, 0, 0, 0]));
        // Moods and timer speech stay on, system messages off: the original
        // compares each parameter with one, so two clears the bit.
        script.add(action(2, 44, 3, [1, 0, 0, 0, 0, 0, 0, 0]));
        script.add(action(3, 51, 4, [1, 0, 0, 0, 0, 0, 0, 0]));
        script.add(action(4, 45, 0, [2, 0, 0, 0, 0, 0, 0, 0]));
        script.finish();
        world.install_script(script);
        world.step();

        assert!(world.script_state.creature_moods());
        assert!(world.script_state.timer_speech());
        assert!(
            !world.script_state.messages_enabled(),
            "a parameter of two is not one, so the bit is cleared"
        );
        assert_eq!(world.script_state.toggles, 0b101);
        assert!(!world.script_state.ignored.contains(&44));
        assert!(!world.script_state.ignored.contains(&51));
    }

    /// mpd4 asks for twenty creatures at level 4. `FUN_004bdbb0` case 0x34
    /// reads the level from `params[3]` and the count from `params[4..7]`;
    /// the old reading took the count as the level, which made mpd4's record
    /// unreachable (no creature passes level 20).
    #[test]
    fn condition_fifty_two_reads_its_level_from_parameter_three() {
        let mut realm = world();
        let twenty = node(1, CONDITION, 52, 0, [5, 0, 1, 4, 20, 0, 0, 0]);
        let one = node(2, CONDITION, 52, 0, [5, 0, 1, 4, 1, 0, 0, 0]);
        assert!(
            !realm.script_holds(&twenty),
            "no creature has reached level 4"
        );
        realm.spawn_creature_at(CreatureKind::Goblin, (6, 6), 4);
        assert!(realm.script_holds(&one), "one goblin starts at level 4");
        assert!(
            !realm.script_holds(&twenty),
            "one creature is not twenty"
        );

        // The level filter is real: a level-1 creature is not at level 4.
        let mut fresh = world();
        fresh.spawn_creature_at(CreatureKind::Goblin, (6, 6), 1);
        assert!(!fresh.script_holds(&one));
    }

    /// The player-facing counts walk the Keeper's own creatures only: a
    /// rival Keeper's army and the map's wild creatures belong to other
    /// players' lists, so conditions 19, 20, 21 and 52 leave them out.
    #[test]
    fn player_creature_counts_leave_rival_and_wild_armies_out() {
        let mut realm = world();
        // The generated starting dungeon has its own creatures.
        realm.creatures.clear();
        realm.spawn_creature_at(CreatureKind::Goblin, (6, 6), 1);
        realm.spawn_creature_at(CreatureKind::Goblin, (7, 6), 1);
        let rival = realm.spawn_creature_at(CreatureKind::Goblin, (8, 6), 1);
        let wild = realm.spawn_creature_at(CreatureKind::Goblin, (9, 6), 1);
        for creature in &mut realm.creatures {
            if creature.id == rival {
                creature.owner = 4;
                creature.morale = 90;
            } else if creature.id == wild {
                creature.owner = crate::NEUTRAL_PLAYER;
                creature.morale = 10;
            }
        }

        // Two of the four creatures are the Keeper's.
        let some = node(1, CONDITION, 19, 0, [5, 0, 0, 0, 2, 0, 0, 0]);
        let three = node(2, CONDITION, 19, 0, [5, 0, 0, 0, 3, 0, 0, 0]);
        assert!(realm.script_holds(&some));
        assert!(!realm.script_holds(&three));

        // The rival's high morale and the wild one's low morale are not the
        // Keeper's mood counts either.
        assert!(realm.script_holds(&node(
            3,
            CONDITION,
            20,
            0,
            [3, 0, 0, 0, 2, 0, 0, 0]
        )));
        assert!(realm.script_holds(&node(
            4,
            CONDITION,
            21,
            0,
            [3, 0, 0, 0, 0, 0, 0, 0]
        )));

        // And so are the level-4 counts mpd4's records ask for.
        let two_at_level_one = node(5, CONDITION, 52, 0, [5, 0, 1, 1, 2, 0, 0, 0]);
        let three_at_level_one = node(6, CONDITION, 52, 0, [5, 0, 1, 1, 3, 0, 0, 0]);
        assert!(realm.script_holds(&two_at_level_one));
        assert!(!realm.script_holds(&three_at_level_one));
    }

    /// The group counter at `player+0x47b` is the living Keeper creatures in
    /// the group; the dying-creature count stays zero because the port
    /// removes a creature the tick it dies.
    #[test]
    fn a_group_of_five_satisfies_mpd3s_record() {
        let mut world = world();
        world.creatures.clear();
        for i in 0..5u32 {
            let mut creature = Creature::new(100 + i, CreatureKind::Troll, (6 + i as i32, 6));
            creature.owner = world.keeper_id();
            world.creatures.push(creature);
        }
        assert_eq!(world.select_group((5, 5), (11, 7)), 5);
        assert_eq!(world.group_count(), 5);
        // mpd3's own record: five grouped creatures.
        assert!(world.script_holds(&node(
            1,
            CONDITION,
            73,
            0,
            [5, 0, 1, 0, 5, 0, 0, 0]
        )));
        // A group that shrank below the target no longer holds it.
        world.creatures.retain(|creature| creature.at != (6, 6));
        assert_eq!(world.group_count(), 4);
        assert!(!world.script_holds(&node(
            2,
            CONDITION,
            73,
            0,
            [5, 0, 1, 0, 5, 0, 0, 0]
        )));
        assert!(world.script_holds(&node(
            3,
            CONDITION,
            74,
            0,
            [2, 0, 0, 0, 0, 0, 0, 0]
        )));
    }

    /// Variable 223 caps a group; the shipped value is 8, and a box holding
    /// more creatures than that selects only the cap.
    #[test]
    fn a_group_stops_at_its_configured_cap() {
        let mut world = world();
        world.creatures.clear();
        for i in 0..6u32 {
            let mut creature = Creature::new(100 + i, CreatureKind::Imp, (6 + i as i32, 6));
            creature.owner = world.keeper_id();
            world.creatures.push(creature);
        }
        assert_eq!(world.group_cap, 8, "the shipped maximum");
        assert_eq!(world.select_group((5, 5), (12, 7)), 6);
        world.set_group_cap(4);
        assert_eq!(world.select_group((5, 5), (12, 7)), 4);
        assert_eq!(world.group_count(), 4);
        world.clear_group();
        assert_eq!(world.group_count(), 0);
    }

    /// The possessed group is built one click at a time, as manual 15.3.1
    /// describes: only the Keeper's living creatures join, a duplicate click
    /// changes nothing, and variable 223 still caps the party.
    #[test]
    fn possession_group_is_built_one_creature_at_a_time() {
        let mut world = world();
        world.creatures.clear();
        for i in 0..3u32 {
            let mut creature = Creature::new(40 + i, CreatureKind::Goblin, (6 + i as i32, 6));
            creature.owner = world.keeper_id();
            world.creatures.push(creature);
        }
        world.creatures[2].owner = 4;
        world.set_group_cap(2);

        assert!(world.add_to_group(40).expect("the first follower"));
        assert!(!world.add_to_group(40).expect("a second click"));
        assert!(
            world.add_to_group(42).is_err(),
            "another Keeper's creature cannot join"
        );
        assert!(world.add_to_group(41).expect("the second follower"));
        assert_eq!(world.group_count(), 2);
        assert!(
            world.add_to_group(40).is_ok(),
            "a duplicate may be clicked again"
        );
        assert_eq!(world.group_count(), 2, "the party still holds two");

        world.creatures[0].hp = 0;
        assert_eq!(world.group_count(), 1, "a dead member is pruned");
        world.clear_group();
        assert_eq!(world.group_count(), 0);
    }

    /// Manual 15.3.1: a grouped creature follows the possessed leader.
    #[test]
    fn a_group_walks_after_its_possessed_leader() {
        let mut world = world();
        world.creatures.clear();
        world.heroes.clear();
        let keeper = world.keeper_id();
        for x in 3..=12 {
            world.grid.set(x, 10, Tile::Dirt);
        }
        let (leader, follower) = (90, 91);
        let mut lead = Creature::new(leader, CreatureKind::Goblin, (12, 10));
        lead.owner = keeper;
        world.creatures.push(lead);
        let mut follow = Creature::new(follower, CreatureKind::Goblin, (4, 10));
        follow.owner = keeper;
        world.creatures.push(follow);
        world.note_possession(leader);
        assert!(world.add_to_group(follower).expect("the follower joins"));
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == follower)
            .expect("the follower is in the world");
        let before = world.creatures[index].at;
        world.step();
        let index = world
            .creatures
            .iter()
            .position(|creature| creature.id == follower)
            .expect("the follower is still in the world");
        let after = world.creatures[index].at;
        assert!(
            (after.0 - 12).abs() + (after.1 - 10).abs()
                < (before.0 - 12).abs() + (before.1 - 10).abs(),
            "the follower moved from {before:?} toward the leader, not {after:?}"
        );
    }

    /// Condition 37 reads the creature's carried gold against its shipped
    /// capacity scaled by the level's gold row. A Troll holds 5000 at level 1.
    #[test]
    fn carried_gold_is_a_percentage_of_capacity() {
        let mut world = world();
        world.creatures.clear();
        let id = world.spawn_creature_at(CreatureKind::Troll, (6, 6), 1);
        world.creatures[0].purse = 2500;
        assert_eq!(world.creatures[0].gold_capacity(), 5000);
        assert_eq!(world.creatures[0].gold_held_percent(), Some(50));
        assert!(world.script_holds_at(
            &node(1, CONDITION, 37, 0, [3, 0, 0, 0, 50, 0, 0, 0]),
            None,
            Some(Subject::Creature(id)),
        ));
        assert!(!world.script_holds_at(
            &node(2, CONDITION, 37, 0, [4, 0, 0, 0, 50, 0, 0, 0]),
            None,
            Some(Subject::Creature(id)),
        ));
        // Level 10 scales the capacity by 120 %, so 2500 is below 50 %.
        world.curves = LevelCurves::default();
        world.curves.set(6, 10, 120);
        world.creatures[0].curves = world.curves;
        world.creatures[0].xp = world.curves.total_xp_for(10);
        assert_eq!(world.creatures[0].gold_capacity(), 6000);
        assert_eq!(world.creatures[0].gold_held_percent(), Some(41));
        // A Skeleton cannot carry gold at all.
        let skeleton = world.spawn_creature_at(CreatureKind::Skeleton, (7, 6), 1);
        world.creatures[1].purse = 100;
        assert!(!world.script_holds_at(
            &node(3, CONDITION, 37, 0, [1, 0, 0, 0, 100, 0, 0, 0]),
            None,
            Some(Subject::Creature(skeleton)),
        ));
    }

    /// Trigger kind 47 asks about the subject player's `KilledByPlayerId`,
    /// not about the realm's outcome: a timeout names no killer, another
    /// player's chain is not this player's word, and a nonzero parameter
    /// selects the killer.
    #[test]
    fn condition_47_reads_the_players_killed_by_word() {
        let mut world = world();
        let keeper = world.keeper_id();
        let killed = |by: u8| node(1, CONDITION, 47, 0, [by, 0, 0, 0, 0, 0, 0, 0]);
        assert!(
            !world.script_holds_at(&killed(0), None, Some(Subject::Player(keeper))),
            "the heart stands, so no word is written"
        );
        world.heart_killed_by = Some(5);
        assert!(
            world.script_holds(&killed(0)),
            "the level chain asks about the Keeper"
        );
        assert!(world.script_holds_at(
            &killed(0), None, Some(Subject::Player(keeper))
        ));
        assert!(
            world.script_holds(&killed(5)),
            "the parameter names the killer"
        );
        assert!(
            !world.script_holds(&killed(4)),
            "another player did not strike the last blow"
        );
        assert!(
            !world.script_holds_at(&killed(0), None, Some(Subject::Player(6))),
            "a chain for a player this realm does not hold has no word"
        );
        // A lost realm with no killer (the time limit) leaves the word unset.
        world.heart_killed_by = None;
        world.outcome = Some(Outcome::Defeat);
        assert!(
            !world.script_holds(&killed(0)),
            "a timeout is not a player killed by another"
        );
    }

    /// The level tick walks the entry chain and the player chains, not every
    /// unreferenced node a map happens to contain.
    #[test]
    fn only_the_entry_and_player_chains_run() {
        let mut world = world();
        world.creatures.clear();
        let mut script = Script::new();
        script.creature_kinds[1] = Some(CreatureKind::Imp);
        // Create Imp for player 3 at (6, 6), (9, 9) and (12, 9).
        script.add(node(10, ACTION, 1, 0, [1, 3, 1, 0, 6, 0, 6, 0]));
        script.add(node(20, ACTION, 1, 0, [1, 3, 1, 0, 9, 0, 9, 0]));
        script.add(node(30, ACTION, 1, 0, [1, 3, 1, 0, 12, 0, 9, 0]));
        script.entry = 10;
        script.player_triggers = vec![(3, 20)];
        script.finish();
        assert_eq!(script.roots.len(), 3, "the graph still has three heads");
        world.install_script(script);
        world.run_script();
        assert_eq!(
            world.creatures.len(),
            2,
            "the entry and the player chain run; the third root is left alone"
        );
    }

    #[test]
    fn a_nested_condition_gates_the_actions_beneath_it() {
        // Flag 0 == 0, whose child is flag 1 == 1, whose child shows text 0.
        fn nested(want: u32) -> Script {
            let mut script = Script::new();
            script.texts = vec!["The portal is open.".to_string()];
            script.add(node(1, CONDITION, 1, 2, [3, 0, 1, 0, 0, 0, 0, 0]));
            script.add(node(2, CONDITION, 1, 3, [3, 1, 1, 0, want as u8, 0, 0, 0]));
            script.add(node(3, ACTION, 4, 0, [0, 0, 0, 0, 0, 0, 0, 0]));
            script.finish();
            script
        }

        let mut blocked = world();
        blocked.install_script(nested(1));
        blocked.step();
        assert_eq!(
            blocked.script_objective(),
            None,
            "the nested flag is still 0, so the action must not run"
        );
        assert!(
            !blocked.script_state.fired.contains_key(&2),
            "the nested condition must not count as fired"
        );

        let mut open = world();
        open.install_script(nested(0));
        open.step();
        assert_eq!(open.script_objective(), Some("The portal is open."));
        assert_eq!(open.script_state.fired.get(&1), Some(&1));
        assert_eq!(open.script_state.fired.get(&2), Some(&1));
    }

    #[test]
    fn a_timer_under_a_once_only_condition_is_still_polled() {
        // MPD6's win: score >= 50,000 starts a 3-second timer whose condition
        // sits under the score condition. The once-only parent must keep its
        // child chain live or the timer never runs.
        let mut world = world();
        let mut script = Script::new();
        // Flag 1 == 1, repeats 1: set flag 2, start timer 0, then timer >= 3
        // wins. The whole spine is one child chain.
        let mut first = node(1, CONDITION, 1, 2, [3, 1, 1, 0, 1, 0, 0, 0]);
        first.next = 0;
        script.add(first);
        let mut flag = node(2, ACTION, 7, 3, [2, 0x0a, 0, 0, 1, 0, 0, 0]);
        flag.next = 3;
        script.add(flag);
        let mut init = node(3, ACTION, 8, 4, [0, 0, 0, 0, 0, 0, 0, 0]);
        init.next = 4;
        script.add(init);
        let mut timer = node(4, CONDITION, 2, 5, [5, 0, 1, 0, 3, 0, 0, 0]);
        timer.next = 0;
        script.add(timer);
        let mut win = node(5, ACTION, 10, 0, [0; 8]);
        win.next = 0;
        script.add(win);
        script.finish();
        world.tick = TICKS_PER_SECOND as u64;
        world.install_script(script);
        world.script_state.flags[1] = 1;
        world.step();
        assert_eq!(world.script_state.flag(2), 1, "the child action ran once");
        assert_eq!(world.script_state.timer(0), 1, "the timer started");
        assert_eq!(world.outcome, None, "one second is not three");
        for _ in 0..3 * TICKS_PER_SECOND {
            world.step();
        }
        assert_eq!(
            world.outcome,
            Some(Outcome::Victory),
            "the timer under the once-only condition expired"
        );
    }

    #[test]
    fn a_child_action_repeats_while_its_condition_says_forever() {
        // Mode 255 leaves the action enabled, so it runs on every tick the
        // condition holds; the action's own repeats byte is not a count.
        let mut world = world();
        let mut script = Script::new();
        let mut condition = node(1, CONDITION, 34, 2, [5, 0, 0, 0, 0, 0, 0, 0]);
        condition.repeats = 255;
        script.add(condition);
        script.add(node(2, ACTION, 7, 0, [3, 0x12, 0, 0, 1, 0, 0, 0]));
        script.finish();
        world.install_script(script);
        world.step();
        world.step();
        assert_eq!(world.script_state.flag(3), 2);
    }

    #[test]
    fn a_zero_repeat_condition_never_runs_its_children() {
        let mut world = world();
        let mut script = Script::new();
        let mut condition = node(1, CONDITION, 34, 2, [5, 0, 0, 0, 0, 0, 0, 0]);
        condition.repeats = 0;
        script.add(condition);
        script.add(node(2, ACTION, 7, 0, [3, 0x0a, 0, 0, 9, 0, 0, 0]));
        script.finish();
        world.install_script(script);
        world.step();
        assert_eq!(world.script_state.flag(3), 0);
    }

    fn installed(world: &World, id: u16) -> ScriptNode {
        *world.script.as_ref().unwrap().get(id).unwrap()
    }

    #[test]
    fn creature_events_are_raised_not_polled() {
        let mut world = world();
        let mut script = Script::new();
        // Kinds 3..16 are raised on a thing's own tree, so a level hook for
        // any of them stays false while the counters move. Picked up, put
        // down and the slap count are still read from the level's state.
        for (id, kind) in [(1, 3), (2, 5), (3, 8), (4, 16), (5, 12), (6, 58), (7, 59), (8, 60)]
        {
            script.add(node(id, CONDITION, kind, 0, [0; 8]));
        }
        script.finish();
        world.install_script(script);

        for id in 1..=8 {
            assert!(!world.script_holds(&installed(&world, id)), "node {id}");
        }

        world.script_state.creatures_created = 1;
        world.script_state.slaps = 1;
        world.script_state.creatures_tortured = 1;
        world.script_state.creatures_dying = 1;
        world.script_state.creatures_afraid = 1;
        for id in 1..=5 {
            assert!(!world.script_holds(&installed(&world, id)), "node {id}");
        }
        // The slap count still answers kind 60.
        assert!(world.script_holds(&installed(&world, 8)));

        world.script_state.creatures_picked_up = 1;
        world.script_state.creatures_dropped = 1;
        assert!(world.script_holds(&installed(&world, 6)));
        assert!(world.script_holds(&installed(&world, 7)));
    }

    #[test]
    fn keeper_spells_and_gui_buttons_hold_after_they_happen() {
        let mut world = world();
        let mut script = Script::new();
        // Keeper spell record 12 (Create Gold), a room button (Lair) and a
        // spell palette button (Thunderbolt).
        script.add(node(1, CONDITION, 29, 0, [0, 12, 1, 0, 0, 0, 0, 0]));
        script.add(node(2, CONDITION, 29, 0, [0, 10, 1, 0, 0, 0, 0, 0]));
        script.add(node(3, CONDITION, 53, 0, [1, 2, 0, 0, 0, 0, 0, 0]));
        script.add(node(4, CONDITION, 53, 0, [5, 6, 0, 0, 0, 0, 0, 0]));
        script.finish();
        world.install_script(script);

        for id in 1..=4 {
            assert!(!world.script_holds(&installed(&world, id)), "node {id}");
        }

        world.mana = 100_000;
        world.cast(crate::Spell::CreateGold).unwrap();
        assert!(world.script_holds(&installed(&world, 1)));
        assert!(
            !world.script_holds(&installed(&world, 2)),
            "a different Keeper spell must not fire the hook"
        );

        world.note_gui_button(1, 2);
        assert!(world.script_holds(&installed(&world, 3)));
        assert!(!world.script_holds(&installed(&world, 4)));
        world.note_gui_button(5, 6);
        assert!(world.script_holds(&installed(&world, 4)));
    }

    #[test]
    fn player_creature_deaths_are_compared_not_latched() {
        let mut world = world();
        let mut script = Script::new();
        // Player creatures killed >= 3.
        script.add(node(1, CONDITION, 22, 0, [5, 0, 0, 0, 3, 0, 0, 0]));
        script.finish();
        world.install_script(script);
        assert!(!world.script_holds(&installed(&world, 1)));
        world.script_state.creatures_killed = 3;
        assert!(world.script_holds(&installed(&world, 1)));
    }

    #[test]
    fn party_incapacitation_starts_from_the_authored_roster() {
        let mut world = world();
        let mut script = Script::new();
        // Party 1's three authored members are all down; party 0 has one.
        script.add(node(1, CONDITION, 64, 0, [3, 1, 0, 0, 3, 0, 0, 0]));
        script.add(node(2, CONDITION, 64, 0, [3, 0, 0, 0, 3, 0, 0, 0]));
        for (party, count) in [(1u8, 3usize), (0, 1)] {
            script.parties.insert(
                party,
                (0..count)
                    .map(|index| ScriptHero {
                        kind: HeroKind::Guard,
                        level: 1,
                        health_percent: 100,
                        at: (4 + index as i32, 4),
                        boss: false,
                        gold: 0,
                        trigger: 0,
                        species: 25,
                    })
                    .collect(),
            );
        }
        script.finish();
        world.install_script(script);

        assert!(
            world.script_holds(&installed(&world, 1)),
            "before the spawn action no member is in play, so the whole roster counts"
        );
        assert!(
            !world.script_holds(&installed(&world, 2)),
            "party zero is its own roster, not the sum: one member misses three"
        );
    }

    #[test]
    fn a_turncoat_stays_in_its_authored_partys_roster() {
        let mut world = world();
        let mut script = Script::new();
        // Party 1 authors one member; at least one of the party is
        // incapacitated, and at least one is killed.
        script.add(node(1, CONDITION, 64, 0, [5, 1, 0, 0, 1, 0, 0, 0]));
        script.add(node(2, CONDITION, 44, 0, [5, 1, 0, 0, 1, 0, 0, 0]));
        script.parties.insert(
            1,
            vec![ScriptHero {
                kind: HeroKind::Guard,
                level: 1,
                health_percent: 100,
                at: (4, 4),
                boss: false,
                gold: 0,
                trigger: 0,
                species: 25,
            }],
        );
        script.finish();
        world.install_script(script);

        let id = world.next_id;
        world.next_id += 1;
        world.heroes.push(Hero {
            id,
            kind: HeroKind::Guard,
            level: 1,
            at: (4, 4),
            facing: (0, -1),
            action_id: 0,
            action_bits: 0,
            action_timer: 0,
            action_flags: 0,
            action_target: (0, 0),
            hp: 10,
            max_hp: 10,
            boss: false,
            damage: 1,
            bounty: 0,
            cooldown: 0,
            move_cooldown: 0,
            enraged: 0,
            poison: 0,
            frozen: 0,
            fear: 0,
            panic: 0,
            slow: 0,
            sleep: 0,
            chicken_timer: 0,
            chicken_original: None,
            turncoat_timer: 0,
            turncoat_player: 0,
            armour_timer: 0,
            invulnerable_timer: 0,
            on_fire_counter: 0,
            on_fire_player: 0,

            lightning_timer: 0,
            purse: 0,
            casino_big_winner_game_tick_remaining: 0,
            casino_big_winner_winnings: 0,
            brain: crate::MessageBrain::default(),
                movement_mode: 0,
                prison_owner: 0,
                combat_pit_fighter: false,
            });
        world.script_state.party_members.insert(1, vec![id]);
        assert!(
            !world.script_holds(&installed(&world, 1)),
            "the authored member is in play"
        );

        world.mana = 100_000;
        world.research = 100_000;
        world.cast(crate::Spell::Turncoat).unwrap();
        assert!(
            world
                .heroes
                .iter()
                .any(|hero| hero.id == id && hero.turncoat_timer > 0),
            "the convert is temporarily turned against its party"
        );
        assert!(
            !world.script_holds(&installed(&world, 1)),
            "the original's convert keeps its party byte, so the roster still holds it"
        );
        assert!(
            !world.script_holds(&installed(&world, 2)),
            "a convert is not a party kill"
        );
    }

    #[test]
    fn a_party_deaths_corpse_window_holds_condition_44() {
        let mut world = world();
        let mut script = Script::new();
        script.add(node(1, CONDITION, 44, 0, [5, 1, 0, 0, 1, 0, 0, 0]));
        script.finish();
        world.install_script(script);
        world.script_state.party_kills.insert(1, 1);
        assert!(world.script_holds(&installed(&world, 1)));
        world.dead_bodies.push(crate::DeadBody {
            at: (4, 4),
            kind: crate::DeadBodyKind::Hero(crate::HeroKind::Guard),
            level: 1,
            health: 1,
            party: Some(1),
        });
        assert!(
            !world.script_holds(&installed(&world, 1)),
            "the corpse still in the level holds the kill count back"
        );
        world.dead_bodies.clear();
        assert!(world.script_holds(&installed(&world, 1)));
    }

    #[test]
    fn party_casualties_are_counted_per_party() {
        let mut world = world();
        let mut script = Script::new();
        // Party 1 has lost a member; party 2 has lost one; captured party 1 >= 1.
        script.add(node(1, CONDITION, 44, 0, [5, 1, 0, 0, 1, 0, 0, 0]));
        script.add(node(2, CONDITION, 44, 0, [5, 2, 0, 0, 1, 0, 0, 0]));
        script.add(node(3, CONDITION, 45, 0, [5, 1, 0, 0, 1, 0, 0, 0]));
        script.add(node(4, CONDITION, 43, 0, [5, 0, 0, 0, 1, 0, 0, 0]));
        // Party 1 has two members down; party 2 has none.
        script.add(node(5, CONDITION, 64, 0, [5, 1, 0, 0, 2, 0, 0, 0]));
        script.add(node(6, CONDITION, 64, 0, [5, 2, 0, 0, 1, 0, 0, 0]));
        script.finish();
        world.install_script(script);

        world.script_state.party_kills.insert(1, 1);
        assert!(world.script_holds(&installed(&world, 1)));
        assert!(!world.script_holds(&installed(&world, 2)));
        assert!(!world.script_holds(&installed(&world, 3)));
        assert!(
            !world.script_holds(&installed(&world, 4)),
            "a kill is not a spawned party"
        );
        assert!(
            !world.script_holds(&installed(&world, 5)),
            "one killed member is not two located"
        );
        assert!(!world.script_holds(&installed(&world, 6)));

        world.script_state.party_captures.insert(1, 1);
        assert!(world.script_holds(&installed(&world, 3)));
        assert!(
            world.script_holds(&installed(&world, 5)),
            "a captured member is down as well as a killed one"
        );
        assert!(!world.script_holds(&installed(&world, 6)));
        world.script_state.parties_spawned.push(1);
        assert!(world.script_holds(&installed(&world, 4)));
    }

    #[test]
    fn room_furniture_counts_the_players_rooms_of_one_kind() {
        let mut world = world();
        let furniture = |comparison: u8, kind: u8, value: u32| {
            node(
                1,
                CONDITION,
                68,
                0,
                [
                    comparison,
                    kind,
                    1,
                    0,
                    value as u8,
                    (value >> 8) as u8,
                    0,
                    0,
                ],
            )
        };

        // The level's heart is a room too, and its furniture is its tiles.
        let heart: u32 = world
            .room_list()
            .iter()
            .filter(|(record, _)| *record == 5)
            .map(|(_, tiles)| tiles.len() as u32)
            .sum();

        // With no room of that kind, "at least one" fails and "fewer than
        // one" holds, which is what level 2 tests before the tutorial room
        // exists.
        assert!(!world.script_holds(&furniture(5, 6, 1)));
        assert!(world.script_holds(&furniture(1, 6, 1)));

        // A 3x3 Library has one interior gate tile and one Book object, and a
        // 3x3 Training Room has one interior Target object; each adds the
        // room's own +1, so both rooms report two furniture.
        for y in 4..7 {
            for x in 4..7 {
                world.grid.set(x, y, crate::Tile::Library);
            }
        }
        for y in 4..7 {
            for x in 8..11 {
                world.grid.set(x, y, crate::Tile::TrainingRoom);
            }
        }

        assert!(world.script_holds(&furniture(5, 6, 1)));
        assert!(
            world.script_holds(&furniture(3, 6, 2)),
            "one library shelf and the room's own +1"
        );
        assert!(!world.script_holds(&furniture(3, 6, 3)));
        assert!(world.script_holds(&furniture(3, 7, 2)));
        assert!(
            !world.script_holds(&furniture(5, 7, 3)),
            "one training target is not two"
        );
        assert!(
            world.script_holds(&furniture(3, 0, 4 + heart)),
            "kind zero sums the rooms: two for the library, two for training and the heart's tiles"
        );
        // A portal is a room only once it is the player's, and the evaluator
        // stores zero furniture for it.
        world.grid.set(7, 7, crate::Tile::Portal);
        assert!(!world.script_holds(&furniture(5, 3, 1)));
        let keeper = world.keeper_id();
        world.grid.set(7, 7, crate::Tile::ClaimedPortal);
        world.grid.set_owner(7, 7, keeper);
        assert!(
            world.room_list().iter().any(|(record, _)| *record == 3),
            "the claimed portal is a room"
        );
        assert!(
            world.script_holds(&furniture(3, 3, 0)),
            "a portal stores no furniture"
        );
        assert!(
            world.script_holds(&furniture(3, 5, heart)),
            "the heart's furniture is its tiles"
        );

        // A 3x3 workshop furnishes its one interior parity tile with a
        // Workshop item object and adds one to the count. Its Floor neighbours
        // are not aligned Rock walls, so the second auto-list block adds
        // nothing.
        for y in 9..14 {
            for x in 9..14 {
                world.grid.set(x, y, crate::Tile::Floor);
            }
        }
        for y in 10..13 {
            for x in 10..13 {
                world.grid.set(x, y, crate::Tile::Workshop);
            }
        }
        assert!(
            world.script_holds(&furniture(3, 10, 2)),
            "one parity object and the +1"
        );
        // The prison reports the original's sentinel, and the temple counts
        // tiles its gate rejects: a 1x1 room rejects its only tile.
        world.grid.set(15, 10, crate::Tile::Prison);
        assert!(world.script_holds(&furniture(3, 11, 0xffff)));
        world.grid.set(15, 12, crate::Tile::Temple);
        assert!(world.script_holds(&furniture(3, 13, 1)));
    }

    /// An action point `(6, 6)..(7, 6)` whose chain tests one condition and,
    /// when it holds, turns tile `(7, 20)` into rock.
    fn action_point_script(kind: u8, params: [u8; 8]) -> Script {
        let mut script = Script::new();
        script.action_points.insert(1, ((6, 6), (7, 6)));
        script.action_point_triggers.insert(1, 10);
        let mut condition = node(10, CONDITION, kind, 11, params);
        condition.repeats = 255;
        script.add(condition);
        script.add(node(11, ACTION, 22, 0, [2, 3, 0, 0, 7, 0, 20, 0]));
        script.finish();
        script
    }

    #[test]
    fn condition_39_compares_exact_good_creature_species() {
        let holds = |kind: u8| {
            let mut world = world();
            let id = world.next_id;
            world.next_id += 1;
            world.heroes.push(Hero {
                id,
                kind: HeroKind::Knight,
                level: 1,
                at: (6, 6),
                facing: (0, -1),
                action_id: 0,
                action_bits: 0,
                action_timer: 0,
                action_flags: 0,
                action_target: (0, 0),
                hp: 100,
                max_hp: 100,
                boss: true,
                damage: 10,
                bounty: 0,
                cooldown: 0,
                move_cooldown: 0,
                enraged: 0,
                poison: 0,
                frozen: 0,
                fear: 0,
                panic: 0,
                slow: 0,
                sleep: 0,
                chicken_timer: 0,
                chicken_original: None,
                turncoat_timer: 0,
                turncoat_player: 0,
                armour_timer: 0,
                invulnerable_timer: 0,
                on_fire_counter: 0,
                on_fire_player: 0,

                lightning_timer: 0,
                purse: 0,
                casino_big_winner_game_tick_remaining: 0,
                casino_big_winner_winnings: 0,
                brain: crate::MessageBrain::default(),
                movement_mode: 0,
                prison_owner: 0,
                combat_pit_fighter: false,
            });
            // A named lord that folds to Knight but keeps species 26.
            world.hero_species.insert(id, 26);
            world.grid.set(7, 20, crate::Tile::Floor);
            world.install_script(action_point_script(
                39,
                [3, 0, kind, 6, 1, 0, 0, 0],
            ));
            world.run_script();
            world.grid.get(7, 20) == Some(crate::Tile::Rock)
        };
        assert!(!holds(13), "the folded kind is not the species");
        assert!(holds(26), "the authored species counts");
        assert!(holds(0), "zero matches any hero");
    }

    #[test]
    fn tagged_tiles_are_counted_inside_the_action_point() {
        let mut world = world();
        world.grid.set(7, 20, crate::Tile::Floor);
        world.grid.set(6, 6, crate::Tile::Rock);
        world.grid.set(7, 6, crate::Tile::Rock);
        // AP Tag Part Of: two tagged tiles, and nothing is tagged yet.
        world.install_script(action_point_script(62, [3, 0, 0, 0, 2, 0, 0, 0]));
        world.run_script();
        assert_eq!(world.grid.get(7, 20), Some(crate::Tile::Floor));
        world.dig_orders.push((6, 6));
        world.run_script();
        assert_eq!(
            world.grid.get(7, 20),
            Some(crate::Tile::Floor),
            "one of two"
        );
        world.dig_orders.push((7, 6));
        world.run_script();
        assert_eq!(world.grid.get(7, 20), Some(crate::Tile::Rock));
        // The same condition in the level's walk is not handled by the
        // original at all, so it stays false even though both tiles are
        // tagged.
        assert!(!world.script_holds(&node(20, CONDITION, 62, 0, [3, 0, 0, 0, 2, 0, 0, 0])));
    }

    #[test]
    fn tag_all_needs_every_taggable_tile_in_the_point() {
        let mut world = world();
        world.grid.set(7, 20, crate::Tile::Floor);
        world.grid.set(6, 6, crate::Tile::Rock);
        world.grid.set(7, 6, crate::Tile::Rock);
        // The record says "less than 99"; the original compares a fixed
        // `tagged >= taggable` and never reads the operator or value.
        world.install_script(action_point_script(69, [0, 0, 0, 0, 99, 0, 0, 0]));
        world.dig_orders.push((6, 6));
        world.run_script();
        assert_eq!(
            world.grid.get(7, 20),
            Some(crate::Tile::Floor),
            "one of two"
        );
        world.dig_orders.push((7, 6));
        world.run_script();
        assert_eq!(world.grid.get(7, 20), Some(crate::Tile::Rock));
    }

    #[test]
    fn claim_all_ignores_the_record_comparison() {
        let mut world = world();
        world.grid.set(7, 20, crate::Tile::Floor);
        world.grid.set(6, 6, crate::Tile::Workshop);
        world.grid.set(7, 6, crate::Tile::Workshop);
        // AP Claim All Of: "less than 99" is never read; both tiles of the
        // point are Workshop slabs, so the condition holds.
        world.install_script(action_point_script(41, [0, 0, 0, 0, 99, 0, 0, 0]));
        world.run_script();
        assert_eq!(world.grid.get(7, 20), Some(crate::Tile::Rock));
    }

    #[test]
    fn claim_part_counts_the_keepers_claimed_tiles() {
        let mut first = world();
        first.grid.set(7, 20, crate::Tile::Floor);
        first.grid.set(6, 6, crate::Tile::Floor);
        first.grid.set_owner(6, 6, 3);
        first.grid.set(7, 6, crate::Tile::Rock);
        // AP Claim Part Of: one of the point's two tiles is the player's.
        first.install_script(action_point_script(40, [3, 3, 0, 0, 1, 0, 0, 0]));
        first.run_script();
        assert_eq!(first.grid.get(7, 20), Some(crate::Tile::Rock));
        // Another Keeper owns nothing in the core.
        let mut other = world();
        other.grid.set(7, 20, crate::Tile::Floor);
        other.grid.set(6, 6, crate::Tile::Floor);
        other.grid.set(7, 6, crate::Tile::Floor);
        other.grid.set_owner(6, 6, 3);
        other.grid.set_owner(7, 6, 3);
        other.install_script(action_point_script(40, [3, 2, 0, 0, 1, 0, 0, 0]));
        other.run_script();
        assert_eq!(other.grid.get(7, 20), Some(crate::Tile::Floor));
    }

    #[test]
    fn claim_all_needs_every_tile_of_the_point() {
        let mut world = world();
        world.grid.set(7, 20, crate::Tile::Floor);
        world.grid.set(6, 6, crate::Tile::Floor);
        world.grid.set_owner(6, 6, 3);
        world.grid.set(7, 6, crate::Tile::Rock);
        // The record's comparison and value are never read: the original
        // fixes the test to the point's own area.
        world.install_script(action_point_script(41, [0, 3, 0, 0, 99, 0, 0, 0]));
        world.run_script();
        assert_eq!(
            world.grid.get(7, 20),
            Some(crate::Tile::Floor),
            "one tile is still unclaimed"
        );
        world.grid.set(7, 6, crate::Tile::Floor);
        world.grid.set_owner(7, 6, 3);
        world.run_script();
        assert_eq!(world.grid.get(7, 20), Some(crate::Tile::Rock));
    }

    #[test]
    fn slab_types_count_one_terrain_in_the_point() {
        let mut first = world();
        first.grid.set(7, 20, crate::Tile::Floor);
        first.grid.set(6, 6, crate::Tile::Gold);
        first.grid.set(7, 6, crate::Tile::Floor);
        // Terrain 6 is Gold: exactly one gold tile in the point.
        first.install_script(action_point_script(42, [3, 0, 6, 0, 1, 0, 0, 0]));
        first.run_script();
        assert_eq!(first.grid.get(7, 20), Some(crate::Tile::Rock));
        // Claimed path is terrain 8: one floor tile, not both.
        let mut other = world();
        other.grid.set(7, 20, crate::Tile::Floor);
        other.grid.set(6, 6, crate::Tile::Gold);
        other.grid.set(7, 6, crate::Tile::Floor);
        other.install_script(action_point_script(42, [3, 0, 8, 0, 2, 0, 0, 0]));
        other.run_script();
        assert_eq!(other.grid.get(7, 20), Some(crate::Tile::Floor));
        // The owner filter needs the tile to be the player's: the one floor
        // tile is, the gold seam is not, so "one claimed-path tile of mine"
        // holds.
        let mut third = world();
        third.grid.set(7, 20, crate::Tile::Floor);
        third.grid.set(6, 6, crate::Tile::Gold);
        third.grid.set(7, 6, crate::Tile::Floor);
        third.grid.set_owner(7, 6, 3);
        third.install_script(action_point_script(42, [3, 3, 8, 0, 1, 0, 0, 0]));
        third.run_script();
        assert_eq!(third.grid.get(7, 20), Some(crate::Tile::Rock));
    }

    #[test]
    fn owner_only_counts_require_the_claimable_terrain_flag() {
        let mut world = world();
        world.grid.set(7, 20, crate::Tile::Floor);
        // A claimed path (code 8, claimable) and a rock (code 2, not), both
        // owned by player 3: only the path matches an owner-only condition.
        world.grid.set(6, 6, crate::Tile::Floor);
        world.grid.set(7, 6, crate::Tile::Rock);
        world.grid.set_owner(6, 6, 3);
        world.grid.set_owner(7, 6, 3);
        world.install_script(action_point_script(40, [3, 3, 0, 0, 1, 0, 0, 0]));
        world.run_script();
        assert_eq!(world.grid.get(7, 20), Some(crate::Tile::Rock));
        let mut rejected = self::world();
        rejected.grid.set(7, 20, crate::Tile::Floor);
        rejected.grid.set(6, 6, crate::Tile::Rock);
        rejected.grid.set(7, 6, crate::Tile::Rock);
        rejected.grid.set_owner(6, 6, 3);
        rejected.grid.set_owner(7, 6, 3);
        rejected.install_script(action_point_script(40, [3, 3, 0, 0, 1, 0, 0, 0]));
        rejected.run_script();
        assert_eq!(rejected.grid.get(7, 20), Some(crate::Tile::Floor));
        // An explicit terrain skips the claimable-flag test: terrain 2 plus
        // owner 3 counts the owned rock, and terrain alone counts unowned.
        let mut explicit = self::world();
        explicit.grid.set(7, 20, crate::Tile::Floor);
        explicit.grid.set(6, 6, crate::Tile::Rock);
        explicit.grid.set(7, 6, crate::Tile::Rock);
        explicit.grid.set_owner(6, 6, 3);
        explicit.install_script(action_point_script(42, [3, 3, 2, 0, 1, 0, 0, 0]));
        explicit.run_script();
        assert_eq!(explicit.grid.get(7, 20), Some(crate::Tile::Rock));
        let mut unowned = self::world();
        unowned.grid.set(7, 20, crate::Tile::Floor);
        unowned.grid.set(6, 6, crate::Tile::Rock);
        unowned.grid.set(7, 6, crate::Tile::Rock);
        unowned.install_script(action_point_script(42, [3, 0, 2, 0, 2, 0, 0, 0]));
        unowned.run_script();
        assert_eq!(unowned.grid.get(7, 20), Some(crate::Tile::Rock));
    }

    #[test]
    fn slab_types_read_the_authored_terrain_code() {
        let mut world = world();
        world.grid.set(7, 20, crate::Tile::Floor);
        world.grid.set(6, 6, crate::Tile::Rock);
        world.grid.set_terrain_code(6, 6, 9);
        world.grid.set(7, 6, crate::Tile::Rock);
        // One Reinforced Wall 9 in the point: it folds to Rock but keeps the
        // code the map authored, so the terrain-9 check counts it.
        world.install_script(action_point_script(42, [3, 0, 9, 0, 1, 0, 0, 0]));
        world.run_script();
        assert_eq!(world.grid.get(7, 20), Some(crate::Tile::Rock));
    }

    #[test]
    fn camera_actions_look_at_the_named_action_point() {
        let mut world = world();
        world.install_script(action_point_script(70, [0, 0, 0, 0, 0, 0, 0, 0]));
        world.script_perform(node(1, ACTION, 26, 0, [1, 0, 0, 0, 0, 0, 0, 0]));
        // AP 1 is `(6, 6)..(7, 6)`; the viewport centres on its middle.
        assert_eq!(world.script_state.camera_target, Some((6, 6)));
        assert_eq!(world.script_state.camera_rotation, None);
        // Rotating around a point asks for the same place, plus the turn the
        // shipped record carries: 180 degrees over four seconds.
        world.script_perform(node(
            2,
            ACTION,
            27,
            0,
            [1, 0, 180, 0, 4, 0, 0, 0],
        ));
        assert_eq!(world.script_state.camera_target, Some((6, 6)));
        assert_eq!(world.script_state.camera_rotation, Some((180, 4000)));
        // A full `0x168` turn wraps to none, as the shipped level 5 records
        // spell a complete circle with 360.
        world.script_perform(node(
            3,
            ACTION,
            27,
            0,
            [1, 0, 0x68, 0x01, 7, 0, 0, 0],
        ));
        assert_eq!(world.script_state.camera_rotation, Some((0, 7000)));
    }

    #[test]
    fn following_a_camera_path_names_its_path_and_action_point() {
        let mut world = world();
        world.install_script(action_point_script(70, [0, 0, 0, 0, 0, 0, 0, 0]));
        // `[path id][action point][once]`, as every shipped record reads.
        world.script_perform(node(1, ACTION, 31, 0, [208, 1, 1, 0, 0, 0, 0, 0]));
        assert_eq!(world.script_state.camera_path, Some((208, 1, true)));
        assert_eq!(world.script_state.camera_target, Some((6, 6)));
        // A second record that plays every time clears the once flag.
        world.script_perform(node(2, ACTION, 31, 0, [58, 1, 0, 0, 0, 0, 0, 0]));
        assert_eq!(world.script_state.camera_path, Some((58, 1, false)));
        // A path aimed at an action point the level does not carry is dropped
        // rather than aimed at the heart.
        world.script_perform(node(3, ACTION, 31, 0, [9, 99, 0, 0, 0, 0, 0, 0]));
        assert_eq!(world.script_state.camera_path, Some((58, 1, false)));
    }

    #[test]
    fn change_room_owner_gives_the_whole_room_away() {
        let mut world = world();
        world.grid.set(4, 4, crate::Tile::Workshop);
        world.grid.set(5, 4, crate::Tile::Workshop);
        world.grid.set(6, 4, crate::Tile::Library);
        // The record's tile is 1-based: `(5, 5)` is the workshop at `(4, 4)`.
        world.script_perform(node(1, ACTION, 49, 0, [0, 4, 0, 0, 5, 0, 5, 0]));
        assert_eq!(world.grid.owner(4, 4), 4);
        assert_eq!(world.grid.owner(5, 4), 4);
        assert_eq!(world.grid.owner(6, 4), 0, "another room keeps its owner");
    }

    #[test]
    fn a_possessed_creature_inside_the_point_fires_it() {
        let mut world = world();
        world.grid.set(7, 20, crate::Tile::Floor);
        world
            .creatures
            .push(Creature::new(1, CreatureKind::Imp, (6, 8)));
        world.note_possession(1);
        world.install_script(action_point_script(70, [0, 3, 0, 0, 0, 0, 0, 0]));
        world.run_script();
        assert_eq!(
            world.grid.get(7, 20),
            Some(crate::Tile::Floor),
            "the possessed creature is outside the point"
        );
        world.creatures[0].at = (6, 6);
        world.run_script();
        assert_eq!(world.grid.get(7, 20), Some(crate::Tile::Rock));
    }

    #[test]
    fn an_action_point_chain_is_not_run_by_the_level_walk() {
        let mut script = action_point_script(34, [5, 0, 0, 0, 0, 0, 0, 0]);
        script.add(node(1, ACTION, 10, 0, [0; 8]));
        script.finish();
        assert!(script.action_point_nodes.contains(&10));
        assert!(script.action_point_nodes.contains(&11));
        assert!(!script.roots.contains(&10));
        assert_eq!(script.roots.iter().copied().collect::<Vec<_>>(), vec![1]);
    }

    /// "When `event` happens to this creature, set flag 5".
    fn creature_flag(event: u8) -> Script {
        let mut script = Script::new();
        script.add(node(10, CONDITION, event, 11, [0; 8]));
        script.add(node(11, ACTION, 7, 0, [5, 0x0A, 0, 0, 1, 0, 0, 0]));
        script.thing_triggers.insert(10);
        script.finish();
        script
    }

    fn give_tree(world: &mut World, id: u32) {
        for creature in &mut world.creatures {
            if creature.id == id {
                creature.trigger = 10;
            }
        }
    }

    #[test]
    fn a_claiming_imp_raises_kind_ten() {
        let mut world = world();
        world.install_script(creature_flag(10));
        world.grid.set(9, 4, crate::Tile::Dirt);
        let imp = world.spawn_creature_at(crate::CreatureKind::Imp, (9, 4), 1);
        give_tree(&mut world, imp);
        world.step();
        assert_eq!(world.grid.get(9, 4), Some(crate::Tile::Floor));
        assert_eq!(world.script_state.flags[5], 1);
    }

    #[test]
    fn a_leaving_creature_raises_kind_sixty_three() {
        let mut world = world();
        world.install_script(creature_flag(63));
        let keeper = world.keeper_id();
        world.grid.set(9, 4, crate::Tile::ClaimedPortal);
        world.grid.set_owner(9, 4, keeper);
        let goblin = world.spawn_creature_at(crate::CreatureKind::Goblin, (9, 4), 1);
        give_tree(&mut world, goblin);
        {
            let creature = world
                .creatures
                .iter_mut()
                .find(|creature| creature.id == goblin)
                .unwrap();
            creature.job = crate::Job::Leaving;
        }
        world.step();
        assert!(
            world.creatures.iter().all(|creature| creature.id != goblin),
            "the creature leaves"
        );
        assert_eq!(world.script_state.flags[5], 1);
    }

    #[test]
    fn a_creature_that_finishes_a_meal_raises_kind_fifty_four() {
        let mut world = world();
        world.install_script(creature_flag(54));
        world.grid.set(9, 4, crate::Tile::Hatchery);
        let goblin = world.spawn_creature_at(crate::CreatureKind::Goblin, (9, 4), 1);
        give_tree(&mut world, goblin);
        // A finished meal needs a real bird on the tile now: hand the
        // kitchen one of the Keeper's own, the way the hatchery lays them.
        let side = world
            .creatures
            .iter()
            .find(|creature| creature.id == goblin)
            .map(|creature| {
                if creature.owner == 0 {
                    world.keeper_id()
                } else {
                    creature.owner
                }
            })
            .unwrap();
        let id = world.next_id;
        world.next_id += 1;
        world.chickens.push(crate::Chicken {
            id,
            owner: side,
            at: (9, 4),
        });
        {
            let creature = world
                .creatures
                .iter_mut()
                .find(|creature| creature.id == goblin)
                .unwrap();
            creature.job = crate::Job::Eat;
            creature.hunger = 1;
        }
        world.step();
        assert_eq!(world.script_state.flags[5], 1);
    }

    #[test]
    fn a_script_can_win_the_level() {
        let mut world = world();
        let mut script = Script::new();
        script.add(node(1, CONDITION, 34, 2, [5, 0, 0, 0, 0, 0, 0, 0]));
        script.add(node(2, ACTION, 10, 0, [0, 0, 0, 0, 0, 0, 0, 0]));
        script.finish();
        world.install_script(script);
        world.step();
        assert_eq!(world.outcome, Some(Outcome::Victory));
    }
}
