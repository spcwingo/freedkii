//! The original's 270-row creature message table and 32-state dispatcher.
//!
//! `0x6CD5A8` holds 270 rows of 25 bytes; only the snapshot byte at `+0x16`
//! (group), the state kind at `+0x17`, and the flags byte at `+0x18` are
//! reproduced here. `0x689C10` holds 32 `0x40`-byte state rows with the
//! enter/think/leave handler addresses, preemption mask, own index, and
//! reaction class. All values were recovered from the start-up constructors
//! at `0x476850` and `0x4745B0`. The dispatcher records the state whose
//! leave/enter handlers fire; `Creature` applies the recovered room-member
//! enter/leave bodies, the kind-0 room-presence handlers `63`, `6b`, `71`,
//! `8a` and `97`, the kind-14 Prison handler `72`, the kind-15 torture
//! handler `7f` and work handler `80`, the torture cleanup handlers
//! `82` and `84`, the kind-0
//! torture ally handler `83` (run at world level), the kind-1 handler
//! `01` (map-update marks, force/Fleeing clear, possessed-follow,
//! Combat Pit and embedded target block), the kind-20 Treasury/Heart
//! handler `b9`, the kind-20 payment handler `ba` (run at world level),
//! kind-21 alarm reaction `d8`, the kind-2 delayed
//! outer-message handler `58`, the recovery handlers `4f`..`55` and
//! `5b`..`5f` (run through `run_kind_recovery_handler_at`), the room-job
//! handlers `61`..`62`, `64`..`6a` and `6c`..`70` (run through
//! `run_kind_room_job_handler_at`), the room-state handlers `73`..`79`
//! and `8e`..`96` (run through `run_kind_room_state_handler_at`), the
//! kind-30 thrown handlers `f4`/`f5` (run through
//! `run_kind_thrown_handler_at`), and the simple per-message
//! bodies `47`, `4e`, `9c`, `c7`, `cc`, `cd`, `d0`,
//! `d1`, `de`, `107`, `108`, `109`, `e0` and `fb` plus the shared no-op
//! rows `37`, `3a`, `81`, `af`, `c6`, `da` and `fa`; both creatures and
//! heroes also run room-use `4c`, Combat Pit `86`..`89`, trap-entry `ce`,
//! timeout `fc`/`fd` and failure `fe`, backed by the modeled timer,
//! target and spawn fields on [`MessageBrain`]. Other per-message bodies
//! still depend on the job and room-object managers and are not ported.
//!
//! The dispatcher `0x471C10` checks the new row against the current row and
//! the state table's preemption mask, fires leave/enter handlers, and updates
//! the brain's current id and entry tick. Handler calls are recorded in
//! [`DispatchOutcome`]; the think count advances through [`MessageBrain::think`]
//! the way `0x471E90` does.

/// Number of message rows in the original table.
pub const MESSAGE_COUNT: usize = 270;
/// Number of creature state entries in the original table.
pub const STATE_COUNT: usize = 32;

/// One row of the message table, reduced to the fields the dispatcher reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageRow {
    /// Row id, equal to the index in [`MESSAGE_COUNT`].
    pub id: u16,
    /// Snapshot byte at row `+0x16`.
    pub group: u8,
    /// State kind at row `+0x17`, indexing [`STATE_TABLE`].
    pub kind: u8,
    /// Flags byte at row `+0x18`.
    pub flags: u8,
}

/// One entry of the 32-state table at `0x689C10`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateEntry {
    /// State index `k`.
    pub id: u8,
    /// Preemption mask at `+0x34`; zero means any state.
    pub preemption_mask: u32,
    /// Enter handler address at `+0x04`, if present.
    pub enter: Option<u32>,
    /// Think handler address at `+0x14`, if present.
    pub think: Option<u32>,
    /// Leave handler address at `+0x24`, if present.
    pub leave: Option<u32>,
    /// Reaction class at `+0x3C`.
    pub reaction_class: u32,
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

// Three bytes (group, kind, flags) per message id; 540 hex digits. The
// literals are generated from the constructor at 0x476850.
const ROW_HEX: &str = concat!(
    "640000000100020001020000020000020001090201090201090201090201",
    "080301080301080301080300080300080300080300080300080300080300",
    "080300080300080300080300080300080300080300080301080301080301",
    "080301080301080301080301080301080301080301080301080301080301",
    "080301080301080301080301080301080301080301080301080301080301",
    "080300080300080300080400080400080401080400080401080401080401",
    "020001020001020001080500080500080500080501080501020001020001",
    "020001030001010003010003010003030704030705030700030700070605",
    "070605070605070905070904070905060a01320001320001090201000101",
    "000101070801070801070800070800070800030701080b01080b01020001",
    "080b01080c01080c01080c01080c01080c01010c01020001080d01080d01",
    "080d01080d01080d01020001010e03010e03010e03010e03010e03010e03",
    "010e02010e02010003020003080000080000080000010f02010f02010f02",
    "010f02010001640000020002011001011001011001011001020001081f01",
    "081f01081f01081119081119081119081119081119081119081119080019",
    "08115c02001901001d01001d01001d01005d08121c081201081201081201",
    "081201081201081201081201081201081201081201080001080001080001",
    "081201081201081201081201081201081201081201081201081201081201",
    "0812010812010812010812010714010714010714010a19010a19010a1901",
    "010746010701010701010701010700010700041603041603041603041603",
    "0416030c18010c18010c1801030000030000030740030742020000020001",
    "0200010107010200010317000317000317000315010d1b010d1b01081201",
    "081201081201081201081201081201011c00011c00011c00011c01011c01",
    "011c00011c01011c05011c05011c05011c01011c01011c01011c01011c05",
    "010701010701020001031d01011e00011e00011e00080000041603041603",
    "0b1a030b1a03030742030742030702020001041603041602081d01020001",
    "0307420307420d1b03081201081200081200030744030700030700030744"
);

/// Return a message row by id, or `None` when the id is out of range.
pub fn message(id: u16) -> Option<MessageRow> {
    let id = usize::from(id);
    if id >= MESSAGE_COUNT {
        return None;
    }
    let bytes = ROW_HEX.as_bytes();
    let base = id * 6;
    let byte_at = |at: usize| -> u8 {
        let high = hex_value(bytes[at]).unwrap_or(0);
        let low = hex_value(bytes[at + 1]).unwrap_or(0);
        (high << 4) | low
    };
    Some(MessageRow {
        id: id as u16,
        group: byte_at(base),
        kind: byte_at(base + 2),
        flags: byte_at(base + 4),
    })
}

/// Return a state entry by kind, or `None` when the kind is out of range.
pub fn state(kind: u8) -> Option<&'static StateEntry> {
    STATE_TABLE.get(usize::from(kind))
}

/// The state table, in state kind order.
pub const STATE_TABLE: [StateEntry; STATE_COUNT] = [
    StateEntry { id: 0, preemption_mask: 0, enter: None, think: None, leave: Some(0x00475450), reaction_class: 2 },
    StateEntry { id: 1, preemption_mask: 0xffffffff, enter: None, think: None, leave: None, reaction_class: 5 },
    StateEntry { id: 2, preemption_mask: 0, enter: None, think: None, leave: None, reaction_class: 5 },
    StateEntry { id: 3, preemption_mask: 0x3, enter: None, think: None, leave: Some(0x00462f60), reaction_class: 29 },
    StateEntry { id: 4, preemption_mask: 0x8002383b, enter: Some(0x004756d0), think: Some(0x00475ce0), leave: Some(0x004765d0), reaction_class: 20 },
    StateEntry { id: 5, preemption_mask: 0x8002383b, enter: Some(0x00475d80), think: Some(0x00475e50), leave: Some(0x00475e00), reaction_class: 20 },
    StateEntry { id: 6, preemption_mask: 0x800a3c3b, enter: Some(0x00475660), think: Some(0x00475980), leave: None, reaction_class: 6 },
    StateEntry { id: 7, preemption_mask: 0xffffffff, enter: None, think: None, leave: None, reaction_class: 6 },
    StateEntry { id: 8, preemption_mask: 0x800a3c3b, enter: None, think: Some(0x00475660), leave: None, reaction_class: 6 },
    StateEntry { id: 9, preemption_mask: 0x800a3c3b, enter: Some(0x00475660), think: Some(0x00475940), leave: Some(0x004758d0), reaction_class: 12 },
    StateEntry { id: 10, preemption_mask: 0x8002383b, enter: Some(0x00475660), think: Some(0x004759b0), leave: None, reaction_class: 5 },
    StateEntry { id: 11, preemption_mask: 0x8002383b, enter: Some(0x004756d0), think: None, leave: Some(0x004765d0), reaction_class: 22 },
    StateEntry { id: 12, preemption_mask: 0x8002383b, enter: Some(0x00476570), think: Some(0x00476600), leave: Some(0x004765d0), reaction_class: 18 },
    StateEntry { id: 13, preemption_mask: 0x8002383b, enter: Some(0x00475ef0), think: Some(0x00475f90), leave: Some(0x004765d0), reaction_class: 21 },
    StateEntry { id: 14, preemption_mask: 0, enter: Some(0x00476400), think: Some(0x00476480), leave: Some(0x004765d0), reaction_class: 16 },
    StateEntry { id: 15, preemption_mask: 0, enter: Some(0x004760f0), think: Some(0x00476230), leave: Some(0x00476160), reaction_class: 17 },
    StateEntry { id: 16, preemption_mask: 0, enter: Some(0x00475820), think: Some(0x00475660), leave: Some(0x004765d0), reaction_class: 21 },
    StateEntry { id: 17, preemption_mask: 0x8002383b, enter: Some(0x004759f0), think: Some(0x00475ab0), leave: Some(0x00475c70), reaction_class: 19 },
    StateEntry { id: 18, preemption_mask: 0x3, enter: None, think: None, leave: None, reaction_class: 6 },
    StateEntry { id: 19, preemption_mask: 0x8002383b, enter: None, think: None, leave: None, reaction_class: 5 },
    StateEntry { id: 20, preemption_mask: 0x800a3c3b, enter: None, think: None, leave: None, reaction_class: 6 },
    StateEntry { id: 21, preemption_mask: 0x80123b7b, enter: None, think: None, leave: None, reaction_class: 6 },
    StateEntry { id: 22, preemption_mask: 0xffffffff, enter: Some(0x004754e0), think: Some(0x00475550), leave: Some(0x00475670), reaction_class: 4 },
    StateEntry { id: 23, preemption_mask: 0xffffffff, enter: None, think: Some(0x00475660), leave: None, reaction_class: 5 },
    StateEntry { id: 24, preemption_mask: 0xffffffff, enter: None, think: None, leave: Some(0x00458a80), reaction_class: 6 },
    StateEntry { id: 25, preemption_mask: 0x801a3f7b, enter: Some(0x00457920), think: None, leave: Some(0x00457940), reaction_class: 6 },
    StateEntry { id: 26, preemption_mask: 0xffffffff, enter: None, think: None, leave: Some(0x00470a80), reaction_class: 5 },
    StateEntry { id: 27, preemption_mask: 0xffffffff, enter: None, think: None, leave: None, reaction_class: 5 },
    StateEntry { id: 28, preemption_mask: 0xffffffff, enter: None, think: Some(0x004756a0), leave: None, reaction_class: 5 },
    StateEntry { id: 29, preemption_mask: 0xffffffff, enter: None, think: None, leave: None, reaction_class: 5 },
    StateEntry { id: 30, preemption_mask: 0xffffffff, enter: None, think: None, leave: None, reaction_class: 5 },
    StateEntry { id: 31, preemption_mask: 0x8002383b, enter: Some(0x00475720), think: Some(0x004757b0), leave: Some(0x004765d0), reaction_class: 21 },
];

/// What one dispatch attempt did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DispatchOutcome {
    /// Whether the call returned 1 (accepted).
    pub accepted: bool,
    /// State kind whose leave handler was called, if any.
    pub left: Option<u8>,
    /// State kind whose enter handler was called, if any.
    pub entered: Option<u8>,
    /// Message id that resulted, when accepted.
    pub current: Option<u16>,
    /// The out flag the original writes: true when a leave handler ran.
    pub changed: bool,
}

/// Per-creature brain message state (`creature+0x24D`).
///
/// The original stores three pointers at `+4`/`+8`/`+0xC` that must all be
/// nonzero; [`MessageBrain`] assumes the creature is live. The `+0xDF` outer
/// id, `+0x10` current id, `+0x40` saved outer id, `+0x18` entry tick and
/// `+0x1C` think count are modelled. Not saved, like `combat_links`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageBrain {
    /// Current message id (`+0x10`).
    pub current: u16,
    /// Outer message id (`+0xDF`) for the delayed kind-2 state.
    pub outer: u16,
    /// Saved outer id (`+0x40`) while a kind-2 message is active.
    pub saved_outer: u16,
    /// Dword at `brain+0xE3`, the delay threshold read by kind-2 handler
    /// `58`. It overlaps the first point dword; the writer remains
    /// unported. Transient and not saved.
    pub kind2_delay: u32,
    /// Tick at which the current message was entered (`+0x18`).
    pub enter_tick: u64,
    /// Think count (`+0x1C`).
    pub think_count: u32,
    /// Destination point (`+0xE3`/`+0xE7`), in tiles. The original stores
    /// 12.12 world coordinates for the kind-2 chase messages. Transient
    /// and not saved, like the rest of the brain.
    pub point: Option<(i32, i32)>,
    /// Kind-2 point target at `brain+0xe3`/`+0xe7` in 12.12 units.
    pub kind2_point: Option<(i32, i32)>,
    /// Kind-2 thing target at `brain+0xe3`/`+0xe5`: the low thing id
    /// word and the class byte. The point bytes `+0xe6`/`+0xea` use
    /// [`Self::kind2_point`]; `+0xee` is the trailing zero dword.
    pub kind2_thing: Option<(u16, u8)>,
    /// Kind-2 countdown at `brain+0xef`, decremented by handler `09`.
    pub kind2_wait: u32,
    /// Kind-2 chase distance threshold at `brain+0xF1`, compared with
    /// the scaled squared target distance by handler `08`. Transient.
    pub kind2_threshold: u32,
    /// Kind-2 chase refresh countdown at `brain+0xF5`, decremented by
    /// handler `08` before rebuilding its stand-off point. Transient.
    pub kind2_chase_wait: u32,
    /// Block byte `+0x34` (`creature+0x525`) written from the fear
    /// delay by handler `08`. Transient and not saved.
    pub kind2_block_34: u8,
    /// Block byte `+0x3F` (`creature+0x530`), the live-target counter
    /// incremented and reset by handler `08`. Transient.
    pub kind2_target_counter: u8,
    /// Block byte `+0x40` (`creature+0x531`), cleared when the counter
    /// exceeds its threshold in handler `08`. Transient.
    pub kind2_block_40: u8,
    /// Block word `+0x3D` (`creature+0x52E`), the next-target id stored
    /// when the counter exceeds its threshold in handler `08`.
    pub kind2_next_target: Option<crate::CombatTarget>,
    /// Low nibble of `creature+0x51C`, the embedded-block selector read
    /// by handler `08` for cleanup and the short stand-off step. The
    /// port has no writer; tests set it. Transient and not saved.
    pub kind2_block_nibble: u8,
    /// First motion endpoint at `+0x84`/`+0x88`, in 12.12 units.
    pub motion_first: (i32, i32),
    /// Second motion endpoint at `+0x8c`/`+0x90`, in 12.12 units.
    pub motion_second: (i32, i32),
    /// Motion done bit `+0x10e` bit 6 read by `0x4cbc50`.
    pub motion_route_done: bool,
    /// Motion route total at `+0xfa`, a port tile-distance stand-in.
    pub motion_route_total: i32,
    /// Motion route remaining at `+0xfe`/`+0x102`, a port stand-in.
    pub motion_route_remaining: i32,
    /// The `creature+0x3da` marker set by handler `06` on arrival.
    pub motion_reached_3da: bool,
    /// Authoritative actor position `+0x1a`/`+0x1e` in 12.12 units.
    ///
    /// The world keeps this current across tile-step moves, kind-2
    /// routes and teleports; `None` before the first sync falls back to
    /// the containing tile's centre. Transient and not saved.
    pub fixed_point: Option<(i32, i32)>,
    /// Trap tile this Rogue is working on (`creature+0x43C`). Saved with
    /// the Rogue's kind-24 state in format 72.
    pub trap_tag: Option<(i32, i32)>,
    /// Alarm reaction tile (`creature+0x438`/`+0x43A`), stored as the
    /// two unsigned tile words the alarm handler `d8` centres. Transient
    /// and not saved; the writer remains unported.
    pub alarm_position: (u16, u16),
    /// Shared scratch deadline (`brain+0xA7`): the engine turn the Rogue
    /// finishes its `0xCB` wait, or the idle chooser's `02`..`05` timer.
    pub disarm_deadline: u64,
    /// Port tick before this Rogue may tackle another trap (`+0x43E`).
    pub disarm_cooldown: u64,
    /// Bit 27 of `thing+0x3e5`, set by the Cyclone impact `0x4a58b0`.
    /// Message `0x104`'s enter handler `0x47bf40` clears it when no
    /// other job is active. Transient and not saved, like the rest of
    /// the brain.
    pub wind_spun: bool,
    /// Byte at `creature+0xf2`. Only bit 0 is modelled: handler `10a`
    /// toggles it on every think, state-15 leave (`0x476160`) toggles
    /// it on the returned thing, and kind-28 handlers `e9` and `ef`
    /// toggle it. Transient and not saved.
    pub thing_f2: u8,
    /// Byte at `creature+0x8f`. Kind-28 handlers `e1`, `e3`, `e9` and
    /// `ef` ramp it toward `0xff` or back to zero. Transient and not
    /// saved.
    pub thing_8f: u8,
    /// Dword at `creature+0x9f`. Only bit 0 is modelled; kind-28
    /// handlers `e1`, `e3`, `e9` and `ef` set or clear it. Transient.
    pub thing_9f: u32,
    /// Stand-in for the owner player-record flags at `+0x76`
    /// (`[creature+0x2a]+0x76`). Only bit 11 (`0x800`) is read, by
    /// kind-28 handler `e1` to skip its early think branch; no writer
    /// is modelled yet. Transient and not saved.
    pub owner_flags_76: u32,
    /// Stand-in for the owner player-record dword at `+0xf26`
    /// (`[creature+0x2a]+0xf26`), read by the `0x44e840` Casino tail
    /// after `ba` pays. Zero runs the purse gate; nonzero skips it. No
    /// writer is modelled yet, so the port starts it zero. Transient
    /// and not saved.
    pub owner_f26: u32,
    /// Stand-in for the front-end overlay word `+0xdfa` of the
    /// `[level+4]+0x10` record read by kind-28 handler `e3`. When set,
    /// `e3` decrements its think count and returns. The headless port
    /// has no overlay, so it starts clear. Transient and not saved.
    pub level_overlay_dfa: bool,
    /// Stand-in for screen id `+0xda8 == 0x12` of the
    /// `[level+4]+0x10` record read by kind-28 handler `e2`. While set,
    /// `e2` decrements its think count; with no front end the port
    /// starts clear so `e2` advances. Transient and not saved.
    pub level_screen_in_play: bool,
    /// Scratch word at `creature+0x64`, set to `0x600` by the indoor
    /// obstacle branch of the Torture Chamber handler `80` and cleared
    /// by `82` and `84`. Transient and not saved, like the rest of the
    /// brain.
    pub torture_word_64: u16,
    /// Scratch word at `creature+0x66`, cleared by the Torture Chamber
    /// handlers `80`, `82`, `84` and `85`. Transient and not saved.
    pub torture_word_66: u16,
    /// Scratch word at `creature+0x68`, an 11-bit angle masked with
    /// `0x7ff` by the Torture Chamber handlers `80` and `85` and cleared
    /// by `82` and `84`. Transient and not saved.
    pub torture_word_68: u16,
    /// Scratch word at `creature+0x95`, the Torture station's X offset
    /// word written by `85`'s outdoor and chair branches. Transient and
    /// not saved.
    pub torture_word_95: u16,
    /// Scratch word at `creature+0x97`, the station's Y offset word.
    pub torture_word_97: u16,
    /// Scratch word at `creature+0x99`, the station offset scale (`0x800`,
    /// `0x200` or zero) written by `85`. Transient and not saved.
    pub torture_word_99: u16,
    /// Facing angle copy at `creature+0xf3` written by `85`. The engine
    /// rotates the real thing facing; the port keeps both the vector and
    /// this audit word. Transient and not saved.
    pub torture_facing: u16,
    /// Saved facing copy at `creature+0x101`, written with `+0xf3` when
    /// `44cd80` finds a wall direction. Transient and not saved.
    pub torture_saved_facing: u16,
    /// Station position copy at `creature+0xf5`/`+0xf9`/`+0xfd`, in 12.12
    /// tile units (the third word is Z, zero here). Transient.
    pub torture_point: (i32, i32, i32),
    /// Wall direction byte at `brain+0xab` (`0xff` when none found).
    pub torture_dir: u8,
    /// Call counter at `brain+0x7e` (`0x471190`). The kind-26 handler `fb`
    /// increments it, returns 1 while the value is at most `0x1e` and
    /// sets movement mode 0 on the 31st call. Handler `f7` compares the
    /// same word against `now + 0x32`. Transient and not saved.
    pub fb_count: u32,
    /// Sound handle at `creature+0x2e` (`d2`, `0x47c0c0`). The original
    /// asks the sound manager to update cue `0xcb` and stores the handle;
    /// the port has no audio manager and keeps a fixed nonzero stand-in.
    /// Transient and not saved.
    pub sound_handle: u32,
    /// Reaction target thing id at `creature+0x4ba`, read by `ff`
    /// (`0x4705b0`) and `103` (`0x4706c0`). Transient and not saved.
    pub reaction_target: Option<u32>,
    /// Scale argument at `creature+0x4d2`, written by `0x487db0` and
    /// driven by `f2` (`0x47c220`). Transient and not saved.
    pub scale: u32,
    /// Scaled size at `creature+0x48`/`+0x4c`, computed by `0x487db0` as
    /// `(scale * base) >> 12`. It starts at the definition scale
    /// (`0x1666` for Horny, `0x1000` otherwise) and is transient.
    pub scaled_size: u32,
    /// Extra scale word at `creature+0x58`, cleared by `0x487db0` on
    /// every scale write. Transient and not saved.
    pub scale_anim_58: u32,
    /// Extra scale word at `creature+0x5c`, cleared by `0x487db0` on
    /// every scale write. Transient and not saved.
    pub scale_anim_5c: u32,
    /// Flag at `creature+0x3cc`; `f2`'s reset branch clears it. The
    /// port only models the clear and treats any nonzero as true.
    pub skip_scale_setting: bool,
    /// Pending Dungeon Heart room cue from handler `0x4a`
    /// (`0x458db0`). The original calls the level's sound trigger with
    /// the Heart room's `+0x421` event word (`14` in `Rooms.kwd` row
    /// 5); the port records the cue here and logs it after the action.
    /// Transient and not saved.
    pub heart_event: Option<u16>,
    /// Bits 17, 18 and 19 of thing `+0x3e5`, rewritten by the reach
    /// query `0x4c6fc0` from its flags: bit 0 is flag `0x02`, bit 1 is
    /// flag `0x04` and bit 2 is flag `0x80`. Handler `0xde` passes
    /// `0x80`, so it sets only bit 2. Transient and not saved.
    pub reach_flags: u8,
    /// Shared roamer scratch deadline at `brain+0xb3`. Handler `56`
    /// returns 0 once this is nonzero and not after the current turn;
    /// handler `57` refreshes it with the idle timer. Transient and not
    /// saved.
    pub roam_deadline: u64,
    /// Roamer box anchor at `brain+0xa7`/`+0xab` (tile coordinates).
    /// Overlaps the shared `brain+0xa7` scratch word in the original.
    /// Transient and not saved.
    pub roam_anchor: (i32, i32),
    /// Roamer box radius at `brain+0xaf`, in tiles. Transient and not
    /// saved.
    pub roam_radius: i32,
    /// Torture victim cell at `brain+0x119`/`+0x11d` (tile coordinates),
    /// written by `7c` and read by `7d` and `7e`. Transient and not
    /// saved.
    pub room_point: (i32, i32),
    /// Last actor cell at `brain+0xb1`/`+0xb5` (tile coordinates), used by
    /// `7e` to notice movement. Transient and not saved.
    pub room_saved: (i32, i32),
    /// GoodJob stored at `brain+0x64` by `0x4734c0` and cleared by the
    /// kind-1 handler `01`. Transient and not saved.
    pub good_job: u32,
    /// GoodAttackPlayerId written by `0x484360` alongside GoodJob.
    /// Transient and not saved.
    pub good_attack_player_id: u8,
    /// GoodJobData written by `0x484360` alongside GoodJob. Transient.
    pub good_job_data: u32,
    /// Party formation coordinate at `brain+0xd7`/`+0xdb` picked by
    /// handlers `b3`/`b4` and tested by `b6`. Transient and not saved.
    pub formation_point: (i32, i32),
    /// Follow target at `brain+0xaf`/`+0xb3`, in tile coordinates, read
    /// by handler `b7`. Transient and not saved.
    pub party_target_point: Option<(i32, i32)>,
    /// Retry countdown at `brain+0xa7` used by handler `b7`.
    /// Transient and not saved.
    pub party_retry_a7: u16,
    /// Retry counter at `brain+0xab` used by handler `b7`.
    /// Transient and not saved.
    pub party_retry_ab: u16,
    /// Embedded target block at `creature+0x4f1`: its `+0x2c` and
    /// `+0x2e` tile words. Read by the kind-1 handler `01`; the writer
    /// remains unported. Transient and not saved.
    pub target_block_x: u16,
    /// Second word of the embedded target block (`+0x2e`).
    pub target_block_y: u16,
    /// Deadline dword of the embedded target block (`+0x30`).
    pub target_block_deadline: u32,
    /// Force vector at `creature+0x103`..`+0x10b`, zeroed by handler
    /// `01` and `0x458ec0`. Transient and not saved.
    pub force_vector: [u32; 3],
    /// `Fleeing` bit 18 of `+0x3e9`, cleared by handler `01`.
    pub fleeing: bool,
    /// `Leaving` bit 14 of `+0x3e5`, set by the portal handlers `bf` and
    /// `c2`. Transient and not saved.
    pub leaving: bool,
    /// Fixed-point point written by portal handlers `be` and `c0`
    /// (`creature+0xf5`). Transient and not saved.
    pub portal_point: Option<(i32, i32)>,
    /// Condition 63 raises queued by the portal departure effect.
    /// Transient and not saved.
    pub portal_condition_raises: u8,
    /// Owner messages `0x3d` queued by the portal departure effect.
    /// Transient and not saved.
    pub portal_owner_messages: u8,
    /// Set when portal handler `c1` removes the actor through vtable
    /// `+0x20`. Transient and not saved.
    pub portal_remove_now: bool,
    /// Spawn point requested by portal handler `be` through `0x4d5680`.
    /// Transient and not saved.
    pub be_spawn_point: Option<(i32, i32)>,
    /// Owner byte handed to `0x4d5680` by handler `be`.
    /// Transient and not saved.
    pub be_spawn_owner_byte: u8,
    /// Whether handler `be` posted `0x50` to its spawned thing.
    /// Transient and not saved.
    pub be_posted_50: bool,
    /// `DeadBodyOnDestroy` bit 5 of `+0x3e5`; heart offer `47` clears it.
    pub dead_body_on_destroy: bool,
    /// `LeaveNoTrace` bit 6 of `+0x3e5`, which suppresses the corpse.
    pub leave_no_trace: bool,
    /// `CreatureDying` bit 21 of `+0x3e5`, read by `0x485190` and `01`.
    pub dying: bool,
    /// `RebelActive` bit 3 of `+0x3e5`, which gates `0x489a40`.
    pub rebel_active: bool,
    /// Possessed-follow target word at `+0x475`.
    pub follow_target: u32,
    /// Possessed-follow timestamp word at `+0x471`.
    pub follow_tick: u32,
    /// Tick on which the hero pass ran a kind-22 message. Transient and
    /// not saved; trap solicitation skips the rest of that tick.
    pub kind22_seen_tick: Option<u64>,
    /// Dword `+0x289`, read by `0x489a40`; the port has no writer.
    pub selector_289: u32,
    /// Other-owner map reveal count at `+0x468`.
    pub map_other_count: u8,
    /// Player word at `+0x469` paired with the map reveal count.
    pub map_other_player: u16,
    /// Action flag byte at `+0x462`, rewritten by the `0x486040`..
    /// `0x486200` setters. Bit 0 is `0x486040`, bit 1 `0x486070`, bit 2
    /// `0x4860a0`, bit 3 `0x4860d0`, bit 4 `0x486190`, bit 5 `0x486100`,
    /// bit 6 `0x486130`, bit 7 `0x486160`, and the `0x486200` writer sets
    /// bit 9 of the surrounding word. It starts `0x09`.
    pub flags_462: u8,
    /// Party id byte at `thing+0x416` (`PartyId`). `spawn_party` writes the
    /// authored party id and sets bit 2 of `+0x462`; `0xff` is the
    /// standalone sentinel the `Things.kld` parser uses. Transient and
    /// not saved; the saved `party_members` roster restores it for the
    /// per-member notification loop.
    pub party_id: u8,
    /// Stored lair id at `+0x3b6`, read by the `0x4604b0` selector.
    /// The `+0x4f5` word is the combat scratch target, not this id.
    pub lair_id: u16,
    /// Tick at `brain+0xb7` before which kind-7 handler `10c` waits.
    /// The enemy-Treasury branch arms it for `0xf0` ticks; transient.
    pub kind7_deadline: u64,
    /// Enemy side picked by kind-7 handler `10c` (`0x4708c0`); transient.
    pub kind7_enemy_side: Option<u8>,
    /// Bit 29 of `+0x3e5`, set by kind-7 `f0` and cleared by `f1`.
    /// Transient and not saved.
    pub kind7_bit29: bool,
    /// Stored lair point at `+0x4f7`/`+0x4f9`, in tiles.
    pub lair_point: Option<(i32, i32)>,
    /// Point post flag at `+0x4fb`, used by the `0x46e650` tail.
    pub point_flag: u8,
    /// Hidden pointer `+0x108` stand-in; blocks `0x49d660`/`0x49d6a0`.
    pub mapped_hidden: bool,
    /// Speech state word at `+0x110`, stored by `0x49d6e0`.
    pub speech_state: u32,
    /// Class trait byte `+0x8b` bit `0x40`, an occupancy mark input.
    pub class_trait_0x40: bool,
    /// Bit 26 of `+0x3e5` (`TileOccupied`) stand-in.
    pub tile_occupied: bool,
    /// Bits 7, 8, 9 and 10 of `+0x3e9`, written by the `0x4861c0`,
    /// `0x4861de`, `0x486200` and `0x48e430` action-start paths.
    pub flags_3e9: u32,
    /// Six event-timer words at `brain+0x20`..`+0x34` (`0x47f290`).
    pub timer_counters: [i32; 6],
    /// Timer threshold at `brain+0x38`; starts at 1 (`0x47f290`).
    pub timer_threshold: i32,
    /// Timer state at `brain+0x3c`: 0 below threshold, 1 in band, 2 over
    /// `0x7fff` (`0x47f4c0`).
    pub timer_state: i32,
    /// Room event postponed by `0x473800` (`0x10` or `0x11`).
    pub timer_room_event: Option<u16>,
    /// Room event argument passed to `0x473800` (the `arg1` word, 8 or 9).
    pub timer_room_event_arg: u16,
    /// Condition raised by `0x473800` when state 2 is entered (`0xb`).
    pub timer_condition: Option<u8>,
    /// `Attacking` bit 2 of `+0x3e5`, set by `0x4873a0`.
    pub attacking: bool,
    /// Attacking target id at `+0x3f8`, set by `0x4873a0` and cleared by
    /// `0x487400`/`0x45e210`.
    pub attacking_id: Option<crate::CombatTarget>,
    /// Spawned thing point at `creature+0xf5` for the trap failure body.
    pub trap_point: Option<(i32, i32)>,
    /// Outcome of the `0x47baa0` type-`0x65` spawn: creator thing id.
    pub trap_spawn_creator: Option<u32>,
    /// Tile where the `0x47baa0` spawned thing was placed.
    pub trap_spawn_point: Option<(i32, i32)>,
    /// Owner word stored on the spawned thing (`word[+0x132]`).
    pub trap_spawn_owner: u16,
    /// Lifetime dword stored on the spawned thing (`0x1388` at `+0x134`).
    pub trap_spawn_timer: u32,
    /// `TorturedDuration` word at `creature+0x4e9`, cleared by the
    /// Torture room-use branch in `0x46d160` and incremented by state-15
    /// think `0x476230` once per cycle.
    pub torture_duration: u16,
    /// State-15 countdown byte at `brain+0xac` (`0x4760f0`/`0x476230`),
    /// loaded with the shipped level cadence 4 on a successful enter.
    pub torture_countdown: u8,
    /// Port stand-in for the saved room slot at `creature+0x3b8` owner:
    /// the room owner captured when state-15 enter succeeds.
    pub torture_room_owner: u8,
    /// Scan-order first tile of the connected Torture Chamber saved on a
    /// successful state-15 enter. The world uses it to scope leave's
    /// `0x4e6d60` station search after the state has been left.
    pub torture_room_anchor: Option<(i32, i32)>,
    /// Whether state-15 enter has run for the current stay. The port
    /// calls the enter check lazily from the world loop because posts
    /// normally carry no room tile.
    pub torture_entered: bool,
    /// Set when a dispatch transitions into state 15, so the world loop
    /// runs the room-dependent enter validation on its next tick. Same-kind
    /// messages such as `0x82` do not set it.
    pub torture_enter_pending: bool,
    /// Set when state-15 leave runs so the world loop applies `0x476160`'s
    /// station `+0x91`/`+0xf2` effects while it holds the grid and room
    /// objects.
    pub torture_leave_pending: bool,
    /// Room owner captured when leave became pending.
    pub torture_leave_room_owner: u8,
    /// Room anchor captured when leave became pending.
    pub torture_leave_room_anchor: Option<(i32, i32)>,
    /// Dword at `brain+0x6e`; handler 01 tries its pending job through
    /// `0x4734c0`, and state-15 leave zeroes it when the voluntary bit
    /// (`+0x3e9` bit 12) is clear. Transient and not saved.
    pub brain_word_6e: u32,
    /// `PaymentNeeded` at `creature+0x463`, billed by kind-20 `ba` and
    /// paid from the current room's gold. Used and cleared by `ba`; the
    /// rooms that set it remain unported. Transient and not saved.
    pub payment_needed: u32,
    /// `PaymentAttempts` at `creature+0x467`; `ba` increments it when the
    /// room cannot pay any of [`MessageBrain::payment_needed`]. Transient
    /// and not saved.
    pub payment_attempts: u8,
    /// Kind-3 manager cell slots `1..=0x10`. Each slot stores the tile
    /// picked by `0x4fcae0`/`0x4fcc70`; `kind3_live` marks occupied slots.
    pub kind3_cells: [(i32, i32); 17],
    /// Occupancy bitmask for [`MessageBrain::kind3_cells`].
    pub kind3_live: u32,
    /// Saved kind-3 mode at `brain+0x98`.
    pub kind3_mode: u8,
    /// Kind-3 flag at `brain+0x99`, set by handler `0b`.
    pub kind3_flag_99: u8,
    /// Kind-3 flag at `brain+0xa2`, cleared by handler `0b`.
    pub kind3_flag_a2: u8,
    /// Kind-3 timer at `brain+0x9e`, decremented by `0a`.
    pub kind3_timer_9e: u8,
    /// Kind-3 deadline at `brain+0x7e`.
    pub kind3_deadline: u64,
    /// Kind-3 target cache at `brain+0x8c`/`+0x90`.
    pub kind3_cache: (i32, i32),
    /// Saved kind-3 state byte at `brain+0x8a`.
    pub kind3_saved_8a: u8,
    /// Kind-3 scratch word at `brain+0x94`.
    pub kind3_word_94: u16,
    /// Kind-3 scratch word at `brain+0x96`.
    pub kind3_word_96: u16,
    /// Kind-3 busy flag at `creature+0x3d0`.
    pub kind3_busy_3d0: u8,
    /// Carried thing id released by the kind-3 leave body.
    pub kind3_carried: Option<crate::CombatTarget>,
    /// Dragged thing id released by the kind-3 leave body.
    pub kind3_dragged: Option<crate::CombatTarget>,
    /// Owner messages queued by kind-3 handler `11`.
    pub kind3_owner_messages: u8,
    /// Set when a kind-3 handler selected a room work bonus.
    pub kind3_room_bonus: bool,
    /// Set when kind-3 handler `1d` collected a room object's reward.
    pub kind3_collected: bool,
    /// Set when kind-3 handler `30` moved a held thing.
    pub kind3_placed: bool,
    /// Kind-3 `creature+0x3c4` thing currently used by the job.
    pub kind3_thing: Option<crate::CombatTarget>,
    /// Kind-22 scratch combat target at `creature+0x4f5`.
    pub combat_target: Option<crate::CombatTarget>,
    /// High nibble of block word `creature+0x51c`.
    pub combat_block_high: u8,
    /// Bit 7 of `creature+0x231`.
    pub combat_flag_231: bool,
    /// Bit 0 of `creature+0x232`.
    pub combat_flag_232: bool,
    /// Stamp slot `creature+0x41a + 4 * combat_block_high`.
    pub combat_stamp_slot: u32,
    /// Stamp `creature+0x426` for the `0x11` attack job.
    pub combat_stamp_11: u32,
    /// Kind-22 handler `f8` scratch point (`brain+0xa7`).
    pub combat_scratch_point: Option<(i32, i32)>,
    /// Kind-22 handler `f8` countdown word.
    pub combat_scratch_count: i32,
    /// Kind-22 handler `f8` target tag (`brain+0xb1`).
    pub combat_target_tag: u32,
    /// Kind-22 handler `100` class-6 thing (`creature+0xa7`).
    pub combat_class6_target: Option<(crate::CombatTarget, (i32, i32))>,
    /// Kind-22 fear delay word `block+0x28`.
    pub combat_block_28: u16,
    /// Kind-22 extra word `creature+0x525`.
    pub combat_count_525: u8,
    /// Kind-22 candidate state word `thing+0x32c`.
    pub combat_state_32c: u16,
    /// Kind-23 handler `d5`/`d6` deadline (`brain+0xab`).
    pub kind23_deadline: u64,
    /// Kind-23 handler `d6` state (`brain+0xa7`).
    pub kind23_state: u16,
    /// Bit 15 of `creature+0x3e5` cleared by `d6`.
    pub kind23_bit15: bool,
    /// Bit 20 of `creature+0x3e5` cleared by kind 25.
    pub kind25_bit20: bool,
    /// Kind-31 handler `8d` position cache (`brain+0xac`/`+0xb0`).
    pub kind31_cache: (i32, i32),
    /// Kind-31 target thing word (`creature+0x3b8`).
    pub kind31_target: u32,
    /// Kind-28 handler `e6` byte at `brain+0xab`. Transient.
    pub kind28_ab: u8,
    /// Kind-28 handler `e6` word at `brain+0x72`, set once. Transient.
    pub kind28_word_72: u8,
    /// Kind-28 handler `ed` level-event word at definition `+0x115`.
    /// Transient.
    pub kind28_level_event: u16,
    /// Cached target point at `brain+0xa9`/`+0xad` for the Library and
    /// Workshop handlers `35`..`42`, in 12.12 units. Transient.
    pub room_target_point: Option<(i32, i32)>,
    /// Manufacturing branch at `brain+0xb9`, written by handler `3f`
    /// (`1` for `0x4ea820`, `2` for the fallback). Transient.
    pub room_branch: u8,
    /// Recovery-kind scratch byte at `brain+0xab`. Transient.
    pub recovery_ab: u8,
    /// Recovery-kind countdown word at `brain+0xa7`. Transient.
    pub recovery_timer: u16,
    /// Recovery-kind angle word at `brain+0xa9`, in 10-bit turns.
    /// Transient.
    pub recovery_angle: u16,
    /// Recovery-kind target thing id at `brain+0xaf`. Transient.
    pub recovery_thing: u32,
    /// Recovery-kind cached point at `brain+0xf5`, in 12.12 units.
    /// Transient.
    pub recovery_point: Option<(i32, i32)>,
    /// Room-job countdown at `brain+0xb1`, in absolute ticks.
    pub room_job_timer: u64,
    /// Room-job scratch word at `brain+0xab`.
    pub room_job_word: u16,
    /// Room-job target thing id at `brain+0xaf`/`+0xb1`.
    pub room_job_thing: u32,
    /// Room-job cached point at `brain+0xb0`/`+0xb5`.
    pub room_job_point: Option<(i32, i32)>,
    /// Training timer slots at `brain+0x41a + slot*4`.
    pub training_stamp: [u64; 4],
    /// Casino target/channel flag at `brain+0xac`.
    pub casino_ac: u8,
    /// Thrown direction at `creature+0x480` (11-bit yaw).
    pub thrown_direction: u16,
    /// Wall-hit flip roll at `creature+0x486`.
    pub wall_hit_flip: i16,
    /// Previous force velocity at `creature+0x48a`.
    pub old_force_velocity: [u32; 3],
    /// Wall-hit damage accumulator at `creature+0x482`.
    pub damage_from_wall_hit: i32,
    /// Player-held target id at `[playerRecord+0x134]`.
    pub held_target: u32,
    /// Player-held scratch word at `[playerRecord+0x136]`.
    pub held_word_136: u16,
    /// Port stand-in for the `+0x460` prison age gate.
    pub prison_ticks: u16,
    /// Wall-hit damage bonus at `brain+0x40`.
    pub wall_damage_bonus: i32,
    /// Set when prison handler `72` should queue the owner
    /// `0x36` manager event. Transient and not saved.
    pub prison_owner_notify: bool,
}

impl Default for MessageBrain {
    fn default() -> Self {
        MessageBrain {
            current: 0,
            outer: 0,
            saved_outer: 0,
            kind2_delay: 0,
            enter_tick: 0,
            think_count: 0,
            point: None,
            kind2_point: None,
            kind2_thing: None,
            kind2_wait: 0,
            kind2_threshold: 0,
            kind2_chase_wait: 0,
            kind2_block_34: 0,
            kind2_target_counter: 0,
            kind2_block_40: 0,
            kind2_next_target: None,
            kind2_block_nibble: 0,
            motion_first: (0, 0),
            motion_second: (0, 0),
            motion_route_done: false,
            motion_route_total: 0,
            motion_route_remaining: 0,
            motion_reached_3da: false,
            fixed_point: None,
            trap_tag: None,
            alarm_position: (0, 0),
            disarm_deadline: 0,
            disarm_cooldown: 0,
            wind_spun: false,
            thing_f2: 0,
            thing_8f: 0,
            thing_9f: 0,
            owner_flags_76: 0,
            owner_f26: 0,
            level_overlay_dfa: false,
            level_screen_in_play: false,
            torture_word_64: 0,
            torture_word_66: 0,
            torture_word_68: 0,
            torture_word_95: 0,
            torture_word_97: 0,
            torture_word_99: 0,
            torture_facing: 0,
            torture_saved_facing: 0,
            torture_point: (0, 0, 0),
            torture_dir: 0xff,
            fb_count: 0,
            sound_handle: 0,
            reaction_target: None,
            scale: 0x1000,
            scaled_size: 0x1000,
            scale_anim_58: 0,
            scale_anim_5c: 0,
            skip_scale_setting: false,
            heart_event: None,
            reach_flags: 0,
            roam_deadline: 0,
            roam_anchor: (0, 0),
            roam_radius: 0,
            room_point: (0, 0),
            room_saved: (0, 0),
            good_job: 0,
            good_attack_player_id: 0,
            good_job_data: 0,
            formation_point: (0, 0),
            party_target_point: None,
            party_retry_a7: 0,
            party_retry_ab: 0,
            target_block_x: 0,
            target_block_y: 0,
            target_block_deadline: 0,
            force_vector: [0; 3],
            fleeing: false,
            leaving: false,
            portal_point: None,
            portal_condition_raises: 0,
            portal_owner_messages: 0,
            portal_remove_now: false,
            be_spawn_point: None,
            be_spawn_owner_byte: 0,
            be_posted_50: false,
            dead_body_on_destroy: true,
            leave_no_trace: false,
            dying: false,
            rebel_active: false,
            follow_target: 0,
            follow_tick: 0,
            kind22_seen_tick: None,
            selector_289: 0,
            map_other_count: 0,
            map_other_player: 0,
            flags_462: 0x09,
            party_id: 0xff,
            lair_id: 0,
            kind7_deadline: 0,
            kind7_enemy_side: None,
            kind7_bit29: false,
            lair_point: None,
            point_flag: 0,
            mapped_hidden: false,
            speech_state: 0,
            class_trait_0x40: false,
            tile_occupied: false,
            flags_3e9: 0,
            timer_counters: [0; 6],
            timer_threshold: 1,
            timer_state: 0,
            timer_room_event: None,
            timer_room_event_arg: 0,
            timer_condition: None,
            attacking: false,
            attacking_id: None,
            trap_point: None,
            trap_spawn_creator: None,
            trap_spawn_point: None,
            trap_spawn_owner: 0,
            trap_spawn_timer: 0,
            torture_duration: 0,
            torture_countdown: 0,
            torture_room_owner: 0,
            torture_room_anchor: None,
            torture_entered: false,
            torture_enter_pending: false,
            torture_leave_pending: false,
            torture_leave_room_owner: 0,
            torture_leave_room_anchor: None,
            brain_word_6e: 0,
            payment_needed: 0,
            payment_attempts: 0,
            kind3_cells: [(0, 0); 17],
            kind3_live: 0,
            kind3_mode: 0,
            kind3_flag_99: 0,
            kind3_flag_a2: 0,
            kind3_timer_9e: 0,
            kind3_deadline: 0,
            kind3_cache: (0, 0),
            kind3_saved_8a: 0,
            kind3_word_94: 0,
            kind3_word_96: 0,
            kind3_busy_3d0: 0,
            kind3_carried: None,
            kind3_dragged: None,
            kind3_owner_messages: 0,
            kind3_room_bonus: false,
            kind3_collected: false,
            kind3_placed: false,
            kind3_thing: None,
            combat_target: None,
            combat_block_high: 0,
            combat_flag_231: false,
            combat_flag_232: false,
            combat_stamp_slot: 0,
            combat_stamp_11: 0,
            combat_scratch_point: None,
            combat_scratch_count: 0,
            combat_target_tag: 0,
            combat_class6_target: None,
            combat_block_28: 0,
            combat_count_525: 0,
            combat_state_32c: 0,
            kind23_deadline: 0,
            kind23_state: 0,
            kind23_bit15: false,
            kind25_bit20: false,
            kind31_cache: (0, 0),
            kind31_target: 0,
            kind28_ab: 0,
            kind28_word_72: 0,
            kind28_level_event: 0,
            room_target_point: None,
            room_branch: 0,
            recovery_ab: 0,
            recovery_timer: 0,
            recovery_angle: 0,
            recovery_thing: 0,
            recovery_point: None,
            room_job_timer: 0,
            room_job_word: 0,
            room_job_thing: 0,
            room_job_point: None,
            training_stamp: [0; 4],
            casino_ac: 0,
            thrown_direction: 0,
            wall_hit_flip: 0,
            old_force_velocity: [0; 3],
            damage_from_wall_hit: 0,
            held_target: 0,
            held_word_136: 0,
            prison_ticks: 0,
            wall_damage_bonus: 0,
            prison_owner_notify: false,
        }
    }
}

impl MessageBrain {
    /// Store the three fields written by `0x484360`.
    pub fn set_good_job(
        &mut self,
        job: u32,
        attack_player_id: u8,
        data: u32,
    ) {
        self.good_job = job;
        self.good_attack_player_id = attack_player_id;
        self.good_job_data = data;
    }

    /// Set one bit of the `+0x462` action flag byte.
    ///
    /// Mirrors the `0x486040` (bit 0), `0x486070` (1), `0x4860a0` (2),
    /// `0x4860d0` (3), `0x486190` (4), `0x486100` (5), `0x486130` (6)
    /// and `0x486160` (7) setters.
    pub fn set_flags_462_bit(&mut self, bit: u8, value: bool) {
        if bit > 7 {
            return;
        }
        let mask = 1u8 << bit;
        if value {
            self.flags_462 |= mask;
        } else {
            self.flags_462 &= !mask;
        }
    }

    /// Set bit 7, 8, 9, 10, 12 or 17 of the `+0x3e9` flag dword.
    ///
    /// Mirrors `0x4861c0` (bit 7), `0x4861de` (bit 8), `0x486200`
    /// (bit 9), the `0x48e430` action-start writer (bit 10),
    /// `TortureVoluntary` (bit 12, read and cleared by state-15 leave
    /// `0x476160`) and `e8`/`e3` (bit 17); other bits are left
    /// unchanged.
    pub fn set_flags_3e9_bit(&mut self, bit: u32, value: bool) {
        if !matches!(bit, 7 | 8 | 9 | 10 | 12 | 17) {
            return;
        }
        let mask = 1u32 << bit;
        if value {
            self.flags_3e9 |= mask;
        } else {
            self.flags_3e9 &= !mask;
        }
    }

    /// Reset the six event timers (`0x47f290`).
    pub fn reset_event_timers(&mut self) {
        self.timer_counters = [0; 6];
        self.timer_threshold = 1;
        self.timer_state = 0;
        self.timer_room_event = None;
        self.timer_room_event_arg = 0;
        self.timer_condition = None;
    }

    /// Reset and rescore the event-timer block (`0x47f2b0`).
    ///
    /// When `enabled` is true the six counters are zeroed; the threshold,
    /// queued room event and condition are preserved. The state is 0 when
    /// the maximum counter is below the threshold, 2 when it is at least
    /// `0x8000`, and 1 otherwise.
    pub fn reset_event_timer_block(&mut self, enabled: bool) {
        if enabled {
            self.timer_counters = [0; 6];
        }
        let best = self.timer_counters.iter().copied().max().unwrap_or(0);
        self.timer_state = if best < self.timer_threshold {
            0
        } else if best < 0x8000 {
            1
        } else {
            2
        };
    }

    /// State-15 leave cleanup (`0x476160`): clear the voluntary bit and
    /// zero the pending-job word at `brain+0x6e` when it was clear. The
    /// station and chair effects on the actor's fixed tile are queued for
    /// the world loop, which owns the room objects and the `+0x91`/`+0xf2`
    /// persistent state. The actor's own `+0xf2` byte is not touched.
    pub fn leave_torture_state(&mut self) {
        if self.flags_3e9 & (1 << 12) == 0 {
            self.brain_word_6e = 0;
        }
        self.set_flags_3e9_bit(12, false);
        if self.torture_entered && !self.torture_leave_pending {
            self.torture_leave_pending = true;
            self.torture_leave_room_owner = self.torture_room_owner;
            self.torture_leave_room_anchor = self.torture_room_anchor;
        }
        self.torture_entered = false;
        self.torture_enter_pending = false;
        self.torture_countdown = 0;
        self.torture_room_owner = 0;
        self.torture_room_anchor = None;
    }

    /// Subtract a timer's own value and rescore (`0x47f410`).
    ///
    /// When `enabled` is true the counter at `index` is reduced by its own
    /// value (zeroed) and the recovered floor path stores `-3`; otherwise
    /// it is unchanged. The state is always rescored: 0 when the maximum is
    /// below `timer_threshold`, 2 when it exceeds `0x7fff`, and 1 otherwise.
    pub fn reset_event_timer_slot(
        &mut self,
        index: usize,
        enabled: bool,
    ) {
        if index >= self.timer_counters.len() {
            return;
        }
        if enabled {
            let current = self.timer_counters[index];
            let zeroed = current.wrapping_sub(current);
            self.timer_counters[index] = if zeroed >= 0 { -3 } else {
                zeroed.max(-3)
            };
        }
        let max = self
            .timer_counters
            .iter()
            .copied()
            .max()
            .unwrap_or(0);
        self.timer_state = if max < self.timer_threshold {
            0
        } else if max > 0x7fff {
            2
        } else {
            1
        };
    }

    /// Advance one event timer (`0x47f4c0`).
    ///
    /// When `enabled` is true the delta is added with the minimum clamped
    /// to `-3`; otherwise the counters are left as they are. The state is 0
    /// when the maximum is below `timer_threshold`, 2 when it exceeds
    /// `0x7fff`, and 1 otherwise. Returns true when the state changed.
    pub fn advance_event_timer(
        &mut self,
        index: usize,
        delta: i32,
        enabled: bool,
    ) -> bool {
        if index >= self.timer_counters.len() {
            return false;
        }
        if enabled {
            let sum = self.timer_counters[index].wrapping_add(delta);
            self.timer_counters[index] = sum.max(-3);
        }
        let max = self
            .timer_counters
            .iter()
            .copied()
            .max()
            .unwrap_or(0);
        let state = if max < self.timer_threshold {
            0
        } else if max > 0x7fff {
            2
        } else {
            1
        };
        let changed = state != self.timer_state;
        self.timer_state = state;
        changed
    }

    /// Advance a timer and queue its room event (`0x473800`).
    ///
    /// `room_event` zero suppresses the event, and a non-positive delta
    /// suppresses it even when the state changed, matching the `jle` after
    /// the state comparison. A transition into state 1 queues event `0x10`
    /// with `room_event` as its first argument; state 2 queues `0x11` and
    /// condition `0xb`.
    pub fn advance_timer_with_room_event(
        &mut self,
        index: usize,
        delta: i32,
        room_event: u16,
        enabled: bool,
    ) -> bool {
        let changed = self.advance_event_timer(index, delta, enabled);
        if changed && delta > 0 && room_event != 0 {
            self.timer_room_event_arg = room_event;
            match self.timer_state {
                1 => self.timer_room_event = Some(0x10),
                2 => {
                    self.timer_room_event = Some(0x11);
                    self.timer_condition = Some(0xb);
                }
                _ => {}
            }
        }
        changed
    }

    /// Take the pending `0x473800` room event and its argument word.
    pub fn take_timer_room_event(&mut self) -> Option<(u16, u16)> {
        let event = self.timer_room_event.take()?;
        let arg = self.timer_room_event_arg;
        self.timer_room_event_arg = 0;
        self.timer_condition = None;
        Some((event, arg))
    }

    /// Resolve the active state kind (`0x472F30`).
    ///
    /// Kind 2 is the delayed outer-message wrapper, so the active kind is
    /// read through the outer message id at `+0xDF`.
    pub fn active_kind(&self) -> Option<u8> {
        let current = message(self.current)?;
        if current.kind == 2 {
            message(self.outer).map(|outer| outer.kind)
        } else {
            Some(current.kind)
        }
    }

    /// Advance the think counter and return the kind whose think handler
    /// `0x471E90` calls, if any.
    ///
    /// The handler increments `brain+0x1c` and resolves the active row. When
    /// the row is kind 2 it compares the kind of the outer id (`+0xdf`) with
    /// the saved outer id (`+0x40`); equal kinds run that state's think slot,
    /// otherwise no think handler is called.
    pub fn think(&mut self) -> Option<u8> {
        self.think_count = self.think_count.saturating_add(1);
        let current = message(self.current)?;
        let kind = if current.kind == 2 {
            let outer = message(self.outer)?;
            let saved = message(self.saved_outer)?;
            if outer.kind != saved.kind {
                return None;
            }
            outer.kind
        } else {
            current.kind
        };
        state(kind).and_then(|entry| entry.think).map(|_| kind)
    }

    /// Adjust the entry stamp the way `FUN_0047BCF0` does.
    ///
    /// `delay` and `percent` are the raw engine-turn delay and the
    /// `GlobalVariables.kwd` variable 181 percentage; `now` and the stored
    /// stamp pass through 32-bit wrapping arithmetic as in the original.
    /// The new stamp moves by `adjust` unless `remaining + adjust` would
    /// exceed `delay`, in which case only the elapsed time is added.
    pub fn adjust_trap_enter_tick(&mut self, now: u64, delay: u32, percent: u32) {
        let start = self.enter_tick as u32;
        let elapsed = (now as u32).wrapping_sub(start);
        let remaining = delay.wrapping_sub(elapsed) as i32;
        let adjust =
            (i64::from(remaining) * i64::from(percent) / 100) as i32;
        let sum = remaining.wrapping_add(adjust);
        let delta = if sum > delay as i32 {
            elapsed as i32
        } else {
            adjust
        };
        self.enter_tick = u64::from(start.wrapping_add(delta as u32));
    }

    /// Run `0x471C10` with `id` as the new message id and `tick` as the
    /// level clock (`0x50B3C0`). Rejected dispatches leave the brain intact.
    pub fn post(&mut self, id: u16, tick: u64) -> DispatchOutcome {
        let rejected = DispatchOutcome {
            accepted: false,
            left: None,
            entered: None,
            current: None,
            changed: false,
        };
        let Some(new_row) = message(id) else {
            return rejected;
        };
        let Some(old_row) = message(self.current) else {
            return rejected;
        };
        // Same-group rule: group 3 kind 0x17 always passes; otherwise a zero
        // kind is rejected, and matching kind is the only other pass.
        let same_group = new_row.group == old_row.group;
        let allowed = if same_group {
            if new_row.group == 3 && new_row.kind == 0x17 {
                true
            } else if new_row.kind == 0 {
                false
            } else {
                new_row.kind == old_row.kind
            }
        } else {
            let effective_id = if old_row.kind == 2 {
                self.outer
            } else {
                self.current
            };
            let Some(effective) = message(effective_id) else {
                return rejected;
            };
            if effective.kind == new_row.kind {
                true
            } else {
                let mask = state(new_row.kind)
                    .map(|entry| entry.preemption_mask)
                    .unwrap_or(0);
                mask == 0
                    || state(effective.kind)
                        .map(|entry| (mask & (1_u32 << entry.id)) != 0)
                        .unwrap_or(false)
            }
        };
        if !allowed {
            return rejected;
        }
        let old_kind = old_row.kind;
        let new_kind = new_row.kind;
        // Old kind 2 posting another kind 2 first reposts id 1; a rejection
        // there aborts the outer dispatch.
        if old_kind == 2 && new_kind == 2 {
            let inner = self.post(1, tick);
            if !inner.accepted {
                return rejected;
            }
        }
        let mut outcome = DispatchOutcome {
            accepted: true,
            left: None,
            entered: None,
            current: Some(id),
            changed: false,
        };
        if new_kind == 2 {
            self.saved_outer = self.current;
            self.current = id;
            self.enter_tick = tick;
            self.think_count = 0;
            return outcome;
        }
        let leave_kind = if old_kind == 2 {
            let effective_id = self.saved_outer;
            let Some(effective) = message(effective_id) else {
                return rejected;
            };
            if effective.kind == new_kind {
                None
            } else {
                Some(effective.kind)
            }
        } else if old_kind == new_kind {
            None
        } else {
            Some(old_kind)
        };
        if let Some(kind) = leave_kind {
            if state(kind).and_then(|entry| entry.leave).is_some() {
                outcome.left = Some(kind);
            }
            self.current = 1;
            outcome.changed = true;
            if state(new_kind).and_then(|entry| entry.enter).is_some() {
                outcome.entered = Some(new_kind);
            }
        }
        self.current = id;
        self.enter_tick = tick;
        self.think_count = 0;
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trap_delay_adjustment_matches_0047bcf0_arithmetic() {
        let mut brain = MessageBrain::default();
        brain.current = 0xfc;
        brain.enter_tick = 100;
        brain.adjust_trap_enter_tick(104, 12, 25);
        // elapsed 4, remaining 8, adjust 2, sum 10 <= 12.
        assert_eq!(brain.enter_tick, 102);
        brain.enter_tick = 100;
        brain.adjust_trap_enter_tick(101, 12, 25);
        // elapsed 1, remaining 11, adjust 2, sum 13 > 12: only elapsed.
        assert_eq!(brain.enter_tick, 101);
        brain.enter_tick = 100;
        brain.adjust_trap_enter_tick(140, 12, 25);
        // Past the delay the truncating adjustment moves the stamp back:
        // elapsed 40, remaining -28, adjust trunc(-7), sum -35 <= 12.
        assert_eq!(brain.enter_tick, 93);
    }

    #[test]
    fn recovered_tables_match_the_constructors() {
        assert_eq!(MESSAGE_COUNT, 270);
        assert_eq!(STATE_COUNT, 32);
        let row0 = message(0).expect("row 0");
        assert_eq!((row0.group, row0.kind, row0.flags), (0x64, 0, 0));
        let row1 = message(1).expect("row 1");
        assert_eq!((row1.group, row1.kind, row1.flags), (0, 1, 0));
        for id in 0..MESSAGE_COUNT {
            let row = message(id as u16).expect("row in range");
            assert_eq!(row.id, id as u16);
            assert!(row.kind < STATE_COUNT as u8);
            assert_ne!(row.kind, 19, "kind 19 has no rows");
        }
        assert_eq!(message(270), None);
        let trap = message(0xce).expect("trap row");
        assert_eq!((trap.group, trap.kind, trap.flags), (3, 7, 0x40));
        let twin = message(0xfd).expect("trap twin");
        assert_eq!(twin.flags, 0x42);
        assert_eq!(message(0x6c).expect("training row").kind, 13);
        let training = state(13).expect("training state");
        assert_eq!(training.enter, Some(0x0047_5ef0));
        assert_eq!(training.think, Some(0x0047_5f90));
        assert_eq!(training.leave, Some(0x0047_65d0));
        assert_eq!(training.reaction_class, 21);
        assert_eq!(state(3).expect("state 3").preemption_mask, 0x3);
        assert_eq!(state(4).expect("state 4").preemption_mask, 0x8002_383b);
        assert_eq!(state(25).expect("state 25").preemption_mask, 0x801a_3f7b);
        assert_eq!(state(31).expect("state 31").preemption_mask, 0x8002_383b);
        assert_eq!(state(32), None);
        for (index, entry) in STATE_TABLE.iter().enumerate() {
            assert_eq!(entry.id as usize, index);
        }
        assert_eq!(state(0).expect("state 0").leave, Some(0x0047_5450));
    }

    #[test]
    fn dispatcher_rules_and_transition_state() {
        let mut brain = MessageBrain::default();
        let out = brain.post(1, 10);
        assert!(out.accepted);
        assert_eq!(brain.current, 1);
        assert_eq!(out.current, Some(1));
        assert_eq!(out.left, Some(0));
        assert_eq!(out.entered, None);
        assert!(out.changed);
        assert_eq!(brain.enter_tick, 10);

        // Current 53 is kind 4; new 10 is kind 3 with mask 0x3, which does
        // not contain state 4's bit.
        brain.current = 53;
        let rejected = brain.post(10, 20);
        assert!(!rejected.accepted);
        assert_eq!(brain.current, 53);
        assert_eq!(brain.enter_tick, 10);

        // Group 3 kind 0x17 always passes the same-group check.
        brain.current = 75;
        let special = brain.post(213, 30);
        assert!(special.accepted);
        assert_eq!(brain.current, 213);

        // In the same group a zero kind is rejected even with a nonzero old.
        brain.current = 75;
        assert!(!brain.post(71, 31).accepted);
        assert_eq!(brain.current, 75);

        // When the current row is kind 2, the preemption test resolves the
        // outer id first. Outer row 2 is kind 0, whose bit is in mask 0x3.
        brain.current = 6;
        brain.outer = 2;
        brain.saved_outer = 2;
        brain.enter_tick = 1;
        let outer = brain.post(10, 40);
        assert!(outer.accepted, "outer row kind 0 admits state 3 mask 3");
        assert_eq!(brain.current, 10);
        assert_eq!(brain.enter_tick, 40);
        assert_eq!(outer.left, Some(0));
        assert!(outer.changed);
    }
}
